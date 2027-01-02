use super::planes::{color_count, edit_mode, luminosity, tone};
use super::view::{color_names, composite_name, duotone_channel_name};
use super::{
    BlendMode, ColorMode, Document, EngineError, LayerContent, LayerId, Rect, Result, Session, Surface, Value, blend_channel, from_rgba, sel, to_rgba,
};

// ---------------------------------------------------------------------------------------------
// Channel references

/// A channel named in params: `"composite"`, a colour name (`"red"`, `"cyan"`, `"lightness"`…),
/// an alpha index (number) or name, `"quickMask"`, `"selection"`, `"transparency"`, `"mask"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChanRef {
    Composite,
    Color(usize),
    Alpha(usize),
    QuickMask,
    Selection,
    Transparency,
    LayerMask,
    /// The layer's vector mask, rasterized (⌘-click its thumbnail, #196).
    VectorMask,
}

/// Resolve channel references; a color-name object cannot fall back to a named alpha channel.
pub fn parse_ref(v: &Value, doc: &Document) -> Option<ChanRef> {
    let mode = edit_mode(doc);
    // Indexed Color and Bitmap rows have a name of their own, unlike the pixels they are stored as.
    let is_doc_name = |name: &str| matches!(doc.mode, ColorMode::Indexed | ColorMode::Bitmap) && name.eq_ignore_ascii_case(composite_name(doc.mode));
    // A Duotone document's one channel goes by the name `channel.list` gives it too, Monotone or Duotone (#30456).
    let is_duotone = |name: &str| duotone_channel_name(doc).is_some_and(|listed| listed.eq_ignore_ascii_case(name));
    match v {
        Value::Number(n) => n.as_u64().map(|i| ChanRef::Alpha(i as usize)),
        Value::Object(o) => {
            if o.len() == 1
                && let Some(name) = o.get("name").and_then(Value::as_str)
            {
                return doc.channels.iter().position(|c| c.name == name).map(ChanRef::Alpha);
            }
            if let Some(name) = o.get("color").and_then(Value::as_str) {
                if is_doc_name(name) || is_duotone(name) {
                    return Some(ChanRef::Composite);
                }
                let names = color_names(mode);
                let k = names.iter().position(|n| n.eq_ignore_ascii_case(name))?;
                Some(if names.len() == 1 { ChanRef::Composite } else { ChanRef::Color(k) })
            } else if let Some(k) = o.get("color").and_then(Value::as_u64) {
                Some(ChanRef::Color(k as usize))
            } else {
                o.get("alpha").and_then(Value::as_u64).map(|i| ChanRef::Alpha(i as usize))
            }
        }
        Value::String(s) => {
            let l = s.to_ascii_lowercase();
            match l.as_str() {
                "composite" | "merged" => return Some(ChanRef::Composite),
                "quickmask" | "quick mask" => return Some(ChanRef::QuickMask),
                "selection" => return Some(ChanRef::Selection),
                "transparency" => return Some(ChanRef::Transparency),
                "mask" | "layermask" => return Some(ChanRef::LayerMask),
                "vectormask" | "vector mask" => return Some(ChanRef::VectorMask),
                _ => {}
            }
            if l == composite_name(mode).to_ascii_lowercase() {
                return Some(ChanRef::Composite);
            }
            if let Some(k) = color_names(mode).iter().position(|n| n.eq_ignore_ascii_case(&l)) {
                return Some(if color_names(mode).len() == 1 { ChanRef::Composite } else { ChanRef::Color(k) });
            }
            // An alpha channel of that very name wins over the Duotone channel's listed name, as it does over Index and Bitmap.
            doc.channels.iter().position(|c| c.name == *s).map(ChanRef::Alpha).or_else(|| (is_doc_name(s) || is_duotone(s)).then_some(ChanRef::Composite))
        }
        _ => None,
    }
}

/// Whether `name`, given as a plain string, would be read by [`parse_ref`] as something other than the
/// alpha channel of that name: `"new"`, a special channel, or a colour or composite channel of any mode.
/// Such a name is given as `{"name": name}`, which is always the alpha channel.
pub(crate) fn reserved_channel_name(name: &str) -> bool {
    const SPECIAL: [&str; 11] =
        ["new", "composite", "merged", "quickmask", "quick mask", "selection", "transparency", "mask", "layermask", "vectormask", "vector mask"];
    const MODES: [ColorMode; 6] = [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale, ColorMode::Indexed, ColorMode::Bitmap];
    SPECIAL.iter().any(|special| special.eq_ignore_ascii_case(name))
        || MODES.iter().any(|&mode| composite_name(mode).eq_ignore_ascii_case(name) || color_names(mode).iter().any(|n| n.eq_ignore_ascii_case(name)))
}

pub(super) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

pub(super) fn doc_index(s: &Session, p: &Value, key: &str) -> Result<usize> {
    match crate::commands::int(p, key).and_then(|v| u64::try_from(v).ok()) {
        Some(i) if (i as usize) < s.documents().len() => Ok(i as usize),
        Some(i) => Err(EngineError::Other(format!("no open document {i}"))),
        None => s.active_index().ok_or(EngineError::NoDocument),
    }
}

/// Alpha channel index from `p[key]` (number or name), checked against the document.
pub(super) fn alpha_index(doc: &Document, p: &Value, key: &str, cmd: &str) -> Result<usize> {
    match p.get(key).and_then(|v| parse_ref(v, doc)) {
        Some(ChanRef::Alpha(i)) if i < doc.channels.len() => Ok(i),
        Some(ChanRef::Alpha(i)) => Err(bad(cmd, format!("no alpha channel {i} (document has {})", doc.channels.len()))),
        _ => Err(bad(cmd, format!("`{key}` must name an alpha channel (index or name)"))),
    }
}

// ---------------------------------------------------------------------------------------------
// Sources (Load Selection, Apply Image, Calculations)

/// Whether a layer has native colour pixels, including a shape the source reader can rasterize.
pub fn has_native_source_pixels(layer: &photocraft_doc::Layer) -> bool {
    layer.surface().is_some() || matches!(&layer.content, LayerContent::Shape(_))
}

/// Native pixel values of a layer or of the merged image over the canvas.
pub(super) fn native_pixels(doc: &Document, layer: Option<LayerId>) -> Result<(Vec<f32>, usize)> {
    native_pixels_in(doc, layer, doc.bounds())
}

/// Native pixel values of a layer or of the merged image over `r`.
pub(super) fn native_pixels_in(doc: &Document, layer: Option<LayerId>, r: Rect) -> Result<(Vec<f32>, usize)> {
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    // The source is read as dense samples over `r`, whatever tiles it stores, then
    // returned as `n` native f32 samples per pixel. Refuse a region past the working budget
    // before reading (an empty canvas can be 300000 px a side).
    let out = (n as u64).saturating_mul(4);
    let px_count = (r.width() as usize)
        .checked_mul(r.height() as usize)
        .ok_or_else(|| crate::allocation::error("reading this channel source", "requested size overflowed"))?;
    match layer {
        Some(id) => {
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let s = match l.surface() {
                Some(s) => s,
                None => {
                    if let LayerContent::Shape(shape) = &l.content {
                        crate::allocation::check_dense(r, out, "reading this channel source")?;
                        let surf =
                            photocraft_compose::shape_paint::compile_shape(doc, shape, photocraft_vector::DEFAULT_TOLERANCE, doc.bounds()).render(fmt, r);
                        return Ok((crate::allocation::read_region(&surf, r, "reading this channel source")?, n));
                    }
                    return Err(EngineError::Other(format!("layer \"{}\" has no pixels", l.name)));
                }
            };
            crate::allocation::check_dense(r, (s.channels() as u64).saturating_mul(4).saturating_add(out), "reading this channel source")?;
            if s.format() == fmt {
                return Ok((crate::allocation::read_region(s, r, "reading this channel source")?, n));
            }
            let raw = crate::allocation::read_region(s, r, "reading this channel source")?;
            let sf = s.format();
            let out_len = px_count.checked_mul(n).ok_or_else(|| crate::allocation::error("reading this channel source", "requested size overflowed"))?;
            let mut converted = crate::allocation::capacity(out_len, "reading this channel source")?;
            for p in raw.chunks_exact(sf.channels()) {
                converted.extend(from_rgba(&fmt, to_rgba(&sf, p)));
            }
            Ok((converted, n))
        }
        None => {
            // The composite is straight RGBA f32.
            crate::allocation::check_dense(r, 16u64.saturating_add(out), "reading this channel source")?;
            let buf = photocraft_compose::render(doc, r);
            let out_len = buf.px.len().checked_mul(n).ok_or_else(|| crate::allocation::error("reading this channel source", "requested size overflowed"))?;
            let mut converted = crate::allocation::capacity(out_len, "reading this channel source")?;
            for p in &buf.px {
                converted.extend(from_rgba(&fmt, *p));
            }
            Ok((converted, n))
        }
    }
}

/// `"layer"` param of a source: a layer id, a layer name (the topmost of that name, as a loaded
/// Photoshop action refers to it), `{"name":"merged"}` for a literal name, `{"background":true}`,
/// or `"merged"` (default). `{"active":true}` needs the document's state: see [`resolve_source_as`].
/// An unknown name or a missing requested Background is an error.
pub(super) fn source_layer(doc: &Document, p: &Value, cmd: &str) -> Result<Option<LayerId>> {
    let name = match p.get("layer") {
        Some(Value::Number(n)) => return Ok(n.as_u64().map(LayerId)),
        Some(v) if *v == serde_json::json!({"background": true}) => {
            return doc.background().map(|l| Some(l.id)).ok_or_else(|| bad(cmd, "the source document has no Background layer"));
        }
        Some(Value::Object(selector)) => selector
            .get("name")
            .filter(|_| selector.len() == 1)
            .and_then(Value::as_str)
            .ok_or_else(|| bad(cmd, "a source layer selector must be {\"active\":true}, {\"background\":true} or {\"name\":\"layer name\"}"))?,
        Some(Value::String(name)) if !name.is_empty() && name != "merged" => name,
        _ => return Ok(None),
    };
    doc.walk()
        .into_iter()
        .rev()
        .find(|(_, _, l)| l.name == name)
        .map(|(_, _, l)| Some(l.id))
        .ok_or_else(|| bad(cmd, format!("no source layer named \"{name}\"")))
}

/// Whether source spec `p` names a layer (a name or `{"name":..}`) its document does not have.
/// Apply Image then records its step and changes nothing, as the reference does (#14506).
pub(super) fn names_missing_layer(s: &Session, p: &Value) -> Result<bool> {
    let doc = &s.documents().get(doc_index(s, p, "document")?).ok_or(EngineError::NoDocument)?.doc;
    let named = match p.get("layer") {
        Some(Value::String(_)) => true,
        Some(Value::Object(o)) => o.len() == 1 && o.get("name").is_some_and(Value::is_string),
        _ => false,
    };
    Ok(named && source_layer(doc, p, "").is_err())
}

/// Apply Image reads "RGB" or an RGB colour channel of a Grayscale source as its Gray (#14506). Only the source:
/// `rgb_as_gray` is off for its mask, which is not measured and keeps refusing them.
fn gray_for_rgb_name(cmd: &str, rgb_as_gray: bool, doc: &Document, v: &Value) -> Option<ChanRef> {
    let name = v.as_str().or_else(|| v.get("color").and_then(Value::as_str))?;
    let rgb = ["rgb", "red", "green", "blue"].iter().any(|n| n.eq_ignore_ascii_case(name));
    (rgb_as_gray && cmd == "image.applyImage" && doc.mode == ColorMode::Grayscale && rgb).then_some(ChanRef::Composite)
}

fn read_plane_fallible(s: &Surface, r: Rect) -> Result<Vec<f32>> {
    let mut v = crate::allocation::read_region(s, r, "reading this channel source")?;
    let ch = s.channels();
    if ch > 1 {
        for i in 0..v.len() / ch {
            v[i] = v[i * ch];
        }
        v.truncate(v.len() / ch);
    }
    Ok(v)
}

/// Planes of channel `r` from document `doc` (`layer` = None: merged). A composite gives one
/// plane per colour channel; everything else gives one plane.
fn ref_planes(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef) -> Result<Vec<Vec<f32>>> {
    ref_planes_in(doc, layer, active, r, doc.bounds())
}

/// Planes of channel `r` from document `doc` over `area` (`layer` = None: merged).
fn ref_planes_in(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef, area: Rect) -> Result<Vec<Vec<f32>>> {
    let colors = color_count(doc);
    let area_px = (area.width() as usize)
        .checked_mul(area.height() as usize)
        .ok_or_else(|| crate::allocation::error("reading this channel source", "requested size overflowed"))?;
    Ok(match r {
        ChanRef::Composite | ChanRef::Color(_) => {
            if let ChanRef::Color(k) = r
                && k >= colors
            {
                return Err(EngineError::Other(format!("no colour channel {k}")));
            }
            // After `native_pixels_in` returns its `n` samples per pixel, the colour planes are
            // built beside them: check that peak first, as `native_pixels_in` only checks its own.
            let n = doc.pixel_format().channels() as u64;
            let plane_count = if matches!(r, ChanRef::Color(_)) { 1 } else { colors as u64 };
            let planes_bytes = plane_count.saturating_mul(4);
            crate::allocation::check_dense(area, n.saturating_mul(4).saturating_add(planes_bytes), "reading this channel source")?;
            let (px, n) = native_pixels_in(doc, layer, area)?;
            match r {
                ChanRef::Color(k) => {
                    let mode = edit_mode(doc);
                    let mut plane = crate::allocation::capacity(area_px, "reading this channel source")?;
                    for p in px.chunks_exact(n) {
                        plane.push(tone(mode, p[k]));
                    }
                    vec![plane]
                }
                _ => {
                    let mut planes = Vec::with_capacity(colors);
                    for c in 0..colors {
                        let mut plane = crate::allocation::capacity(area_px, "reading this channel source")?;
                        for p in px.chunks_exact(n) {
                            plane.push(p[c]);
                        }
                        planes.push(plane);
                    }
                    planes
                }
            }
        }
        ChanRef::Alpha(i) => {
            let ch = doc.channels.get(i).ok_or_else(|| EngineError::Other(format!("no alpha channel {i}")))?;
            crate::allocation::check_dense(area, (ch.surface.channels() as u64).saturating_mul(4), "reading this channel source")?;
            let mut plane = read_plane_fallible(&ch.surface, area)?;
            // A spot channel stores ink (1 = solid) but reads as its tone, as in Photoshop.
            if ch.spot.is_some() {
                for v in &mut plane {
                    *v = 1.0 - *v;
                }
            }
            vec![plane]
        }
        ChanRef::QuickMask => {
            let qm = doc.quick_mask.as_ref().ok_or_else(|| EngineError::Other("not in Quick Mask mode".into()))?;
            crate::allocation::check_dense(area, (qm.surface.channels() as u64).saturating_mul(4), "reading this channel source")?;
            vec![read_plane_fallible(&qm.surface, area)?]
        }
        ChanRef::Selection => {
            crate::allocation::check_dense(area, 4, "reading this channel source")?;
            vec![
                sel::try_mask_from_surface(doc.selection.as_ref(), area)
                    .map_err(|e| crate::allocation::error("reading this channel source", &e.to_string()))?,
            ]
        }
        ChanRef::Transparency => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("transparency needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            match l.surface() {
                Some(s) => {
                    crate::allocation::check_dense(area, 20, "reading this channel source")?;
                    let mut px = crate::allocation::filled(area_px, [0.0f32; 4], "reading this channel source")?;
                    s.read_rgba_into(area, &mut px);
                    let mut alpha = crate::allocation::capacity(area_px, "reading this channel source")?;
                    for p in &px {
                        alpha.push(p[3]);
                    }
                    vec![alpha]
                }
                // A shape can have no pixel cache yet (for example after loading a document).
                // Use its existing renderer rather than treating it as a canvas-wide fill.
                None => match &l.content {
                    LayerContent::Shape(shape) => {
                        crate::allocation::check_dense(area, 20, "reading this channel source")?;
                        let rgba = photocraft_vector::CompiledShape::with_frames(shape, photocraft_vector::DEFAULT_TOLERANCE, doc.bounds(), doc.bounds())
                            .render_rgba(area);
                        let mut alpha = crate::allocation::capacity(rgba.len(), "reading this channel source")?;
                        for p in &rgba {
                            alpha.push(p[3]);
                        }
                        vec![alpha]
                    }
                    // Groups, adjustment and fill layers cover the whole canvas as a channel source (Apply Image,
                    // Calculations). Loading the transparency of a group that isn't an artboard as a selection loads
                    // nothing instead (`selection::group_transparency`, #17050).
                    _ => {
                        crate::allocation::check_dense(area, 4, "reading this channel source")?;
                        vec![crate::allocation::filled(area_px, 1.0, "reading this channel source")?]
                    }
                },
            }
        }
        ChanRef::LayerMask => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("layer mask needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let m = l.mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no mask", l.name)))?;
            crate::allocation::check_dense(area, (m.surface.channels() as u64).saturating_mul(4), "reading this channel source")?;
            vec![read_plane_fallible(&m.surface, area)?]
        }
        ChanRef::VectorMask => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("vector mask needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let m = l.vector_mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no vector mask", l.name)))?;
            crate::allocation::check_dense(area, 4, "reading this channel source")?;
            // The path's shape, whether or not the mask is enabled (as Photoshop loads it).
            let shape = photocraft_doc::VectorMask { enabled: true, density: 1.0, feather: 0.0, ..m.clone() };
            vec![photocraft_vector::vector_mask_values(&shape, area)]
        }
    })
}

/// Reduce one native composite pixel to the grayscale value [`gray_plane_in`] produces for it.
fn gray_from_native_pixel(doc: &Document, native: &[f32]) -> Result<f32> {
    let colors = color_count(doc);
    if colors == 1 {
        return Ok(native.first().copied().unwrap_or(0.0));
    }
    let fmt = doc.pixel_format();
    if fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8 && native.len() >= 3 {
        use craft_cms::{Builtin, TransformOptions};

        let profile = crate::color_cmds::document_profile(doc);
        if profile.same_bytes(Builtin::Srgb.profile()) {
            let error = |e| EngineError::Other(format!("RGB to Gray conversion failed: {e}"));
            let transform = craft_cms::cached(&profile, Builtin::GrayGamma22.profile(), TransformOptions::default()).map_err(error)?;
            let mut out = [0.0; 16];
            transform.eval(&[native[0], native[1], native[2]], &mut out).map_err(error)?;
            return Ok(out[0]);
        }
    }
    let mut px = vec![0.0f32; fmt.channels()];
    for (c, v) in native.iter().take(colors).enumerate() {
        px[c] = *v;
    }
    if fmt.alpha && colors < px.len() {
        px[colors] = 1.0;
    }
    Ok(luminosity(to_rgba(&fmt, &px)))
}

/// One grayscale plane (composites reduce to Gray, as in Calculations).
pub(super) fn gray_plane(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef) -> Result<Vec<f32>> {
    gray_plane_in(doc, layer, active, r, doc.bounds())
}

/// One grayscale plane over `area` (composites reduce to Gray, as in Calculations).
pub(super) fn gray_plane_in(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef, area: Rect) -> Result<Vec<f32>> {
    let mut planes = ref_planes_in(doc, layer, active, r, area)?;
    if planes.len() == 1
        && let Some(only) = planes.pop()
    {
        return Ok(only);
    }
    let fmt = doc.pixel_format();
    // This CMS transform matches the measured default sRGB/RGB8 Gray values (#14512).
    // Other profiles, depths and modes are unmeasured and must keep their existing conversion.
    if fmt.mode == photocraft_color::ColorMode::Rgb
        && fmt.sample == photocraft_color::SampleType::U8
        && let [red, green, blue] = planes.as_slice()
    {
        use craft_cms::{Builtin, TransformOptions};
        use rayon::prelude::*;

        let profile = crate::color_cmds::document_profile(doc);
        if profile.same_bytes(Builtin::Srgb.profile()) {
            let error = |e| EngineError::Other(format!("RGB to Gray conversion failed: {e}"));
            let transform = craft_cms::cached(&profile, Builtin::GrayGamma22.profile(), TransformOptions::default()).map_err(error)?;
            return red
                .par_iter()
                .zip(green)
                .zip(blue)
                .map_init(
                    || [0.0; 16],
                    |out, ((&r, &g), &b)| {
                        transform.eval(&[r, g, b], out).map_err(error)?;
                        Ok(out[0])
                    },
                )
                .collect();
        }
    }
    let n = planes.first().map_or(0, Vec::len);
    let mut out = crate::allocation::capacity(n, "reading this channel source")?;
    let mut px = vec![0.0f32; fmt.channels()];
    for i in 0..n {
        for (c, p) in planes.iter().enumerate() {
            px[c] = p[i];
        }
        if fmt.alpha {
            px[planes.len()] = 1.0;
        }
        out.push(luminosity(to_rgba(&fmt, &px)));
    }
    Ok(out)
}

/// A source spec `{document?, layer?, channel, invert?}` checked and resolved against the session
/// (sizes must match), ready to read on any thread. Reading its pixels
/// ([`ResolvedSource::planes`]) renders composites and walks whole channels, which on a large
/// document takes seconds, so a background job calls [`resolve_source`] on the UI thread and
/// [`ResolvedSource::planes`] on its worker.
pub(super) struct ResolvedSource {
    doc: std::sync::Arc<Document>,
    r: ChanRef,
    layer: Option<LayerId>,
    active: Option<LayerId>,
    merged_transparency: bool,
    gray: bool,
    invert: bool,
}

pub(super) fn resolve_source(s: &Session, p: &Value, cmd: &str, gray: bool) -> Result<ResolvedSource> {
    resolve_source_as(s, p, cmd, gray, true)
}

/// [`resolve_source`]; `rgb_as_gray` off keeps refusing RGB channel names on a Grayscale document (an Apply Image mask).
fn resolve_source_as(s: &Session, p: &Value, cmd: &str, gray: bool, rgb_as_gray: bool) -> Result<ResolvedSource> {
    let di = doc_index(s, p, "document")?;
    let st = &s.documents()[di];
    let target = s.active().ok_or(EngineError::NoDocument)?;
    if st.doc.size != target.doc.size {
        return Err(bad(cmd, format!("source document \"{}\" is {}×{}; it must match the target size", st.doc.name, st.doc.size.width, st.doc.size.height)));
    }
    // Apply Image reads only a source of the target's bit depth (#14480); its dialog lists no other.
    if cmd == "image.applyImage" && st.doc.depth != target.doc.depth {
        return Err(bad(
            cmd,
            format!(
                "source document \"{}\" is {} bit; it must match the target's bit depth ({} bit)",
                st.doc.name,
                st.doc.depth.bits(),
                target.doc.depth.bits()
            ),
        ));
    }
    let r = if p.get("channel") == Some(&serde_json::json!({"targeted": true})) {
        // Resolve on replay, before the calculation creates a channel. A string selector would
        // collide with an existing alpha named "targeted".
        st.channel_view.refuse_all_inks(cmd)?;
        match st.channel_view.target {
            super::view::ChannelTarget::Color(k) if st.channel_view.selected_colors.len() <= 1 => ChanRef::Color(k),
            super::view::ChannelTarget::Alpha(i) => ChanRef::Alpha(i),
            super::view::ChannelTarget::Composite if color_count(&st.doc) == 1 => ChanRef::Composite,
            _ => return Err(bad(cmd, "the source must target one colour or alpha channel")),
        }
    } else {
        p.get("channel")
            .map_or(Some(ChanRef::Composite), |v| parse_ref(v, &st.doc).or_else(|| gray_for_rgb_name(cmd, rgb_as_gray, &st.doc, v)))
            .ok_or_else(|| bad(cmd, "unknown `channel`"))?
    };
    let layer = if p.get("layer") == Some(&serde_json::json!({"active": true})) {
        Some(st.active_layer.ok_or_else(|| bad(cmd, "the source document has no active layer"))?)
    } else {
        source_layer(&st.doc, p, cmd)?
    };
    // An explicit merged transparency source reads all visible layers. An omitted layer
    // retains the existing active-layer transparency behavior.
    let merged_transparency = r == ChanRef::Transparency && p.get("layer").is_some_and(|v| v == "merged");
    Ok(ResolvedSource {
        doc: st.doc.clone(),
        r,
        layer,
        active: st.active_layer,
        merged_transparency,
        gray,
        invert: p.get("invert").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Whether a lowered Calculations preview can reduce every source without changing its geometry.
pub fn calculations_proxy_faithful(session: &Session, params: &Value) -> bool {
    const CMD: &str = "image.calculations";
    let faithful = |key, rgb_as_gray| {
        let spec = source_spec(params, key, key).unwrap_or_else(|| serde_json::json!({}));
        if key == "mask" && spec.get("channel").is_none_or(|c| c == "none") {
            return true;
        }
        // A bad source is not previewable; OK still runs normal command validation.
        resolve_source_as(session, &spec, CMD, true, rgb_as_gray).is_ok_and(|source| source.proxy_faithful())
    };
    faithful("source1", true) && faithful("source2", true) && faithful("mask", false)
}

fn uncached_shape(layer: &photocraft_doc::Layer) -> bool {
    matches!(&layer.content, LayerContent::Shape(shape) if shape.cache.is_none())
}

fn visible_unscaled_content(layers: &[photocraft_doc::Layer]) -> bool {
    layers.iter().filter(|layer| layer.visible).any(|layer| {
        // The proxy downsamples a matching cache, but leaves procedural pattern placement unchanged.
        let uncached_pattern = matches!(&layer.content, LayerContent::Fill(fill @ photocraft_doc::Fill::Pattern { .. })
            if layer.fill_cache.as_ref().is_none_or(|cache| &cache.fill != fill));
        uncached_shape(layer) || uncached_pattern || layer.children().is_some_and(visible_unscaled_content)
    })
}

impl ResolvedSource {
    fn proxy_faithful(&self) -> bool {
        let doc = &self.doc;
        let merged = || photocraft_compose::proxy::proxy_faithful(doc) && !visible_unscaled_content(&doc.layers);
        match self.r {
            ChanRef::Composite | ChanRef::Color(_) => {
                if let Some(id) = self.layer {
                    doc.layer(id).is_some_and(|layer| !uncached_shape(layer))
                } else {
                    merged()
                }
            }
            ChanRef::Transparency if self.merged_transparency => merged(),
            ChanRef::Transparency => self.layer.or(self.active).and_then(|id| doc.layer(id)).is_none_or(|layer| !uncached_shape(layer)),
            ChanRef::VectorMask => {
                self.layer.or(self.active).and_then(|id| doc.layer(id)).and_then(|layer| layer.vector_mask.as_ref()).is_none_or(|mask| mask.path.is_empty())
            }
            _ => true,
        }
    }

    /// Refuses a document-level channel the source doesn't have (an alpha or colour index, Quick
    /// Mask), without reading pixels: [`Self::planes`] refuses the same.
    pub(super) fn check_channel(&self) -> Result<()> {
        match self.r {
            ChanRef::Alpha(i) if i >= self.doc.channels.len() => Err(EngineError::Other(format!("no alpha channel {i}"))),
            ChanRef::Color(k) if k >= color_count(&self.doc) => Err(EngineError::Other(format!("no colour channel {k}"))),
            ChanRef::QuickMask if self.doc.quick_mask.is_none() => Err(EngineError::Other("not in Quick Mask mode".into())),
            _ => Ok(()),
        }
    }

    /// Whether the source is a vector mask without a path, not inverted by the command. Loaded as a selection
    /// it selects the whole canvas, also when it hides all (#31394). Its values ([`Self::planes`]), which
    /// Calculations and Apply Image read, stay the ones it masks with.
    pub(super) fn is_empty_vector_mask(&self) -> bool {
        self.r == ChanRef::VectorMask
            && !self.invert
            && self.layer.or(self.active).and_then(|id| self.doc.layer(id)).and_then(|l| l.vector_mask.as_ref()).is_some_and(|m| m.path.is_empty())
    }

    /// Apply Image refuses Transparency of Merged as its source on a document with a Background,
    /// whose merged alpha is solid (#14506). Its mask keeps reading it, so only the source asks.
    pub(super) fn refuse_merged_transparency_on_background(&self, cmd: &str) -> Result<()> {
        if self.merged_transparency && self.doc.background().is_some() {
            return Err(bad(cmd, "Could not complete the command because a required channel reference was not provided."));
        }
        Ok(())
    }

    /// A layer's transparency over only the part of the canvas it can cover, as `(band, plane)`:
    /// the plane is the layer's alpha inside `band` and the layer is transparent outside it.
    /// `None` when the source is not one layer's own transparency with a transparent default
    /// pixel (merged, inverted, a Background without alpha, a shape with no pixel cache): use
    /// [`Self::planes`] then.
    ///
    /// [`Self::planes`] reads the whole canvas as RGBA `f32` to keep one channel of it: on a
    /// gigapixel canvas that is tens of gigabytes of working memory and seconds of conversion,
    /// even for a layer that covers a corner. This reads the alpha samples alone, only inside
    /// the layer's tiles, in parallel rows.
    /// `canceled` is asked between batches of rows: once it says so the rest are left unread
    /// (the caller then drops the result).
    pub(super) fn transparency_band(&self, canceled: &dyn Fn() -> bool) -> Option<(photocraft_geom::Rect, Vec<f32>)> {
        if self.r != ChanRef::Transparency || self.merged_transparency || self.invert {
            return None;
        }
        let doc = &*self.doc;
        let s = doc.layer(self.layer.or(self.active)?)?.surface()?;
        let fmt = s.format();
        if !fmt.alpha {
            return None;
        }
        let a = fmt.mode.color_channels();
        // Untiled pixels read as the default pixel: it must be transparent for them to be skipped.
        if s.default_pixel().get(a).is_none_or(|v| *v != 0.0) {
            return None;
        }
        let band = s.tile_bounds().intersect(&doc.bounds());
        if band.is_empty() {
            return Some((photocraft_geom::Rect::EMPTY, Vec::new()));
        }
        let w = band.width() as usize;
        let mut plane = vec![0.0f32; w * band.height() as usize];
        // Rows in parallel, a batch at a time, checking for cancellation between batches.
        const BATCH_ROWS: usize = 256;
        for (k, batch) in plane.chunks_mut(w * BATCH_ROWS).enumerate() {
            if canceled() {
                break;
            }
            let row = |(i, out): (usize, &mut [f32])| s.sample_row_strided(band.y0 + (k * BATCH_ROWS + i) as i32, band.x0, 1, a, out);
            #[cfg(not(target_arch = "wasm32"))]
            {
                use rayon::prelude::*;
                batch.par_chunks_mut(w).enumerate().for_each(row);
            }
            #[cfg(target_arch = "wasm32")]
            batch.chunks_mut(w).enumerate().for_each(row);
        }
        Some((band, plane))
    }

    /// Validate that the source's channel and layer exist without reading pixels.
    pub(super) fn validate(&self) -> Result<()> {
        let doc = &*self.doc;
        match self.r {
            ChanRef::Composite | ChanRef::Color(_) => {
                if let ChanRef::Color(k) = self.r
                    && k >= color_count(doc)
                {
                    return Err(EngineError::Other(format!("no colour channel {k}")));
                }
                if let Some(id) = self.layer {
                    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                    if l.surface().is_none() && !matches!(&l.content, LayerContent::Shape(_)) {
                        return Err(EngineError::Other(format!("layer \"{}\" has no pixels", l.name)));
                    }
                }
            }
            ChanRef::Alpha(i) => {
                if i >= doc.channels.len() {
                    return Err(EngineError::Other(format!("no alpha channel {i}")));
                }
            }
            ChanRef::QuickMask => {
                if doc.quick_mask.is_none() {
                    return Err(EngineError::Other("not in Quick Mask mode".into()));
                }
            }
            ChanRef::Selection => {}
            ChanRef::Transparency => {
                if !self.merged_transparency {
                    let id = self.layer.or(self.active).ok_or_else(|| EngineError::Other("transparency needs a layer".into()))?;
                    doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                }
            }
            ChanRef::LayerMask => {
                let id = self.layer.or(self.active).ok_or_else(|| EngineError::Other("layer mask needs a layer".into()))?;
                let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                if l.mask.is_none() {
                    return Err(EngineError::Other(format!("layer \"{}\" has no mask", l.name)));
                }
            }
            ChanRef::VectorMask => {
                let id = self.layer.or(self.active).ok_or_else(|| EngineError::Other("vector mask needs a layer".into()))?;
                let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                if l.vector_mask.is_none() {
                    return Err(EngineError::Other(format!("layer \"{}\" has no vector mask", l.name)));
                }
            }
        }
        Ok(())
    }

    /// If every pixel in `area` is known without reading tiles to produce the same grayscale value
    /// (after `self.invert`), return that value; otherwise `Ok(None)`.
    pub(super) fn uniform_gray_in(&self, area: Rect) -> Result<Option<f32>> {
        let doc = &*self.doc;
        let apply_invert = |v: f32| if self.invert { 1.0 - v } else { v };
        let val = match self.r {
            ChanRef::Alpha(i) => {
                let ch = doc.channels.get(i).ok_or_else(|| EngineError::Other(format!("no alpha channel {i}")))?;
                if !surface_is_uniform_in(&ch.surface, area) {
                    return Ok(None);
                }
                let v = ch.surface.default_pixel().first().copied().unwrap_or(0.0);
                if ch.spot.is_some() { 1.0 - v } else { v }
            }
            ChanRef::QuickMask => {
                let qm = doc.quick_mask.as_ref().ok_or_else(|| EngineError::Other("not in Quick Mask mode".into()))?;
                if !surface_is_uniform_in(&qm.surface, area) {
                    return Ok(None);
                }
                qm.surface.default_pixel().first().copied().unwrap_or(0.0)
            }
            ChanRef::Selection => match doc.selection.as_ref() {
                None => 0.0,
                Some(s) if surface_is_uniform_in(s, area) => s.default_pixel().first().copied().unwrap_or(0.0),
                Some(_) => return Ok(None),
            },
            ChanRef::LayerMask => {
                let id = self.layer.or(self.active).ok_or_else(|| EngineError::Other("layer mask needs a layer".into()))?;
                let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                let m = l.mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no mask", l.name)))?;
                if !surface_is_uniform_in(&m.surface, area) {
                    return Ok(None);
                }
                m.surface.default_pixel().first().copied().unwrap_or(0.0)
            }
            ChanRef::Transparency => {
                if self.merged_transparency {
                    if !merged_is_empty_in(doc, area) {
                        return Ok(None);
                    }
                    0.0
                } else {
                    let id = self.layer.or(self.active).ok_or_else(|| EngineError::Other("transparency needs a layer".into()))?;
                    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                    match l.surface() {
                        Some(s) if surface_is_uniform_in(s, area) => to_rgba(&s.format(), &s.default_pixel())[3],
                        None if !matches!(&l.content, LayerContent::Shape(_)) => 1.0,
                        _ => return Ok(None),
                    }
                }
            }
            ChanRef::Color(k) => {
                if k >= color_count(doc) {
                    return Err(EngineError::Other(format!("no colour channel {k}")));
                }
                let fmt = doc.pixel_format();
                let native = match self.layer {
                    Some(id) => {
                        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                        let Some(s) = l.surface() else { return Ok(None) };
                        if !surface_is_uniform_in(s, area) {
                            return Ok(None);
                        }
                        if s.format() == fmt { s.default_pixel() } else { from_rgba(&fmt, to_rgba(&s.format(), &s.default_pixel())).into_iter().collect() }
                    }
                    None => {
                        if !merged_is_empty_in(doc, area) {
                            return Ok(None);
                        }
                        from_rgba(&fmt, [0.0; 4]).into_iter().collect()
                    }
                };
                tone(edit_mode(doc), native.get(k).copied().unwrap_or(0.0))
            }
            ChanRef::Composite => {
                let fmt = doc.pixel_format();
                let native: Vec<f32> = match self.layer {
                    Some(id) => {
                        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                        let Some(s) = l.surface() else { return Ok(None) };
                        if !surface_is_uniform_in(s, area) {
                            return Ok(None);
                        }
                        if s.format() == fmt { s.default_pixel() } else { from_rgba(&fmt, to_rgba(&s.format(), &s.default_pixel())).into_iter().collect() }
                    }
                    None => {
                        if !merged_is_empty_in(doc, area) {
                            return Ok(None);
                        }
                        from_rgba(&fmt, [0.0; 4]).into_iter().collect()
                    }
                };
                gray_from_native_pixel(doc, &native)?
            }
            ChanRef::VectorMask => return Ok(None),
        };
        Ok(Some(apply_invert(val)))
    }

    /// One grayscale plane of this source over `area` (used by banded Calculations).
    pub(super) fn gray_plane_in(&self, _cmd: &str, area: Rect) -> Result<Vec<f32>> {
        let doc = &*self.doc;
        let mut plane = if self.merged_transparency {
            crate::allocation::check_dense(area, 20, "reading this channel source")?;
            let buf = photocraft_compose::render(doc, area);
            let mut alpha = crate::allocation::capacity(buf.px.len(), "reading this channel source")?;
            for p in &buf.px {
                alpha.push(p[3]);
            }
            alpha
        } else {
            gray_plane_in(doc, self.layer, self.active, self.r, area)?
        };
        if self.invert {
            for v in &mut plane {
                *v = 1.0 - *v;
            }
        }
        Ok(plane)
    }

    /// The source's planes over its document's canvas (the heavy part of a source spec).
    pub(super) fn planes(&self, cmd: &str) -> Result<Vec<Vec<f32>>> {
        let doc = &*self.doc;
        let mut planes = if self.merged_transparency {
            vec![photocraft_compose::render(doc, doc.bounds()).px.iter().map(|p| p[3]).collect()]
        } else if self.gray {
            vec![gray_plane(doc, self.layer, self.active, self.r)?]
        } else {
            ref_planes(doc, self.layer, self.active, self.r)?
        };
        // Guard every caller (`.remove(0)` / `src[0]`) against an empty source.
        if planes.is_empty() {
            return Err(bad(cmd, "the source has no channels"));
        }
        if self.invert {
            for pl in &mut planes {
                for v in pl.iter_mut() {
                    *v = 1.0 - *v;
                }
            }
        }
        Ok(planes)
    }
}

/// True when `s` stores no tiles intersecting `area`, so every pixel in `area` equals `s.default_pixel()`.
fn surface_is_uniform_in(s: &Surface, area: Rect) -> bool {
    s.tile_count() == 0 || area.tiles().all(|tc| s.tile(tc).is_none())
}

/// True when `layers` contains any visible Adjustment or Filter layer (including inside visible groups),
/// which can modify transparent `[0, 0, 0, 0]` backdrop RGB values even when `composite_bounds` is empty.
fn has_visible_global_layer(layers: &[photocraft_doc::Layer]) -> bool {
    layers.iter().filter(|l| l.visible).any(|l| match &l.content {
        LayerContent::Adjustment(_) | LayerContent::Filter(_) => true,
        LayerContent::Group(g) => has_visible_global_layer(&g.children),
        _ => false,
    })
}

/// True when `photocraft_compose::render(doc, area)` is guaranteed to produce `[0.0; 4]` everywhere in `area`.
fn merged_is_empty_in(doc: &Document, area: Rect) -> bool {
    if doc.mode == ColorMode::Multichannel || has_visible_global_layer(&doc.layers) {
        return false;
    }
    let canvas = doc.bounds();
    doc.layers.iter().filter(|l| l.visible).all(|l| photocraft_compose::composite_bounds(l, canvas).is_some_and(|bounds| bounds.intersect(&area).is_empty()))
}

// ---------------------------------------------------------------------------------------------
// Blending (Apply Image / Calculations)

/// Apply Image / Calculations blending: the separable layer modes, Darker Color and Lighter Color,
/// plus Add and Subtract with scale and offset. Calculations treats Darker Color and Lighter Color
/// as Normal, and only for 8-bit RGB and grayscale sources (#14513).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blending {
    Mode(BlendMode),
    Add { scale: f32, offset: f32 },
    Subtract { scale: f32, offset: f32 },
}

impl Blending {
    pub fn parse(p: &Value) -> std::result::Result<Self, String> {
        let name = p.get("blending").and_then(Value::as_str).unwrap_or("multiply");
        let scale = p.get("scale").and_then(Value::as_f64).unwrap_or(1.0).clamp(1.0, 2.0) as f32;
        let offset = p.get("offset").and_then(Value::as_f64).unwrap_or(0.0).clamp(-255.0, 255.0) as f32 / 255.0;
        match name.to_ascii_lowercase().as_str() {
            "add" => Ok(Blending::Add { scale, offset }),
            "subtract" => Ok(Blending::Subtract { scale, offset }),
            other => match crate::commands::parse_blend(other) {
                Some(m)
                    if (m.is_separable() || matches!(m, BlendMode::DarkerColor | BlendMode::LighterColor))
                        && !matches!(m, BlendMode::Dissolve | BlendMode::PassThrough) =>
                {
                    Ok(Blending::Mode(m))
                }
                _ => Err(format!("unsupported blending `{other}`")),
            },
        }
    }

    /// Darker Color or Lighter Color: they take the whole pixel from whichever side has the lower
    /// or higher luminosity, so a colour target blends them per pixel, not with [`Self::apply`].
    pub fn whole_pixel(self) -> Option<BlendMode> {
        match self {
            Blending::Mode(m @ (BlendMode::DarkerColor | BlendMode::LighterColor)) => Some(m),
            _ => None,
        }
    }

    /// Blend `top` (the source) onto `base` (the target). On one plane Darker Color and Lighter
    /// Color are Darken and Lighten.
    pub fn apply(self, base: f32, top: f32) -> f32 {
        match self {
            Blending::Mode(BlendMode::DarkerColor) => blend_channel(BlendMode::Darken, base, top),
            Blending::Mode(BlendMode::LighterColor) => blend_channel(BlendMode::Lighten, base, top),
            Blending::Mode(m) => blend_channel(m, base, top),
            Blending::Add { scale, offset } => (base + top) / scale + offset,
            Blending::Subtract { scale, offset } => (base - top) / scale + offset,
        }
        .clamp(0.0, 1.0)
    }

    /// The same blend for Apply Image's 8-bit path, where the reference application divides in
    /// whole levels and drops the remainder: (50 + 255) / 2 = 152.5 becomes 152, not 153 (#14490).
    /// Only that case is measured, so Calculations, 16 and 32-bit targets, a blend mode and every
    /// attenuated blend keep [`Blending::apply`].
    pub fn apply_truncated_at_8bit(self, base: f32, top: f32) -> f32 {
        let v = self.apply(base, top);
        match self {
            Blending::Add { .. } | Blending::Subtract { .. } => {
                // `apply` already clamped to 0..=1, so this keeps the whole levels at or below the
                // quotient. The 1e-3 of a level is tolerance, not a bias: `base` and `top` are whole
                // levels already, so a quotient that is one too (328 / 2 = 164) only misses it by
                // f32 noise and must not drop to the level below.
                ((f64::from(v) * 255.0 + 1e-3).trunc() / 255.0) as f32
            }
            // A blend mode divides nothing, so there is nothing to truncate.
            Blending::Mode(_) => v,
        }
    }
}

/// A source spec from `p[key]`, or from flat `<prefix>Document` / `<prefix>Layer` /
/// `<prefix>Channel` / `<prefix>Invert` keys (what the generic dialog form sends).
pub(crate) fn source_spec(p: &Value, key: &str, prefix: &str) -> Option<Value> {
    if let Some(v) = p.get(key) {
        return Some(v.clone());
    }
    let mut m = serde_json::Map::new();
    for (k, field) in [("document", "Document"), ("layer", "Layer"), ("channel", "Channel"), ("invert", "Invert")] {
        match p.get(format!("{prefix}{field}")) {
            None | Some(Value::Null) => {}
            Some(Value::String(s))
                if s.is_empty()
                    || (k == "layer"
                        && s == "merged"
                        && !p.get(format!("{prefix}Channel")).and_then(Value::as_str).is_some_and(|channel| channel.eq_ignore_ascii_case("transparency"))) => {}
            Some(v) => {
                m.insert(k.into(), v.clone());
            }
        }
    }
    (!m.is_empty()).then_some(Value::Object(m))
}

pub(super) fn resolve_mask(s: &Session, p: &Value, cmd: &str) -> Result<Option<ResolvedSource>> {
    match source_spec(p, "mask", "mask") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(m) if m.get("channel").is_none_or(|c| c == "none") => Ok(None),
        Some(m) => {
            // Apply Image ignores a mask from a document of another size (#14506).
            let size = s.documents().get(doc_index(s, &m, "document")?).map(|d| d.doc.size);
            if cmd == "image.applyImage" && size != s.active().map(|d| d.doc.size) {
                return Ok(None);
            }
            Ok(Some(resolve_source_as(s, &m, cmd, true, false)?))
        }
    }
}

pub(super) fn mask_plane(s: &Session, p: &Value, cmd: &str) -> Result<Option<Vec<f32>>> {
    let Some(mask) = resolve_mask(s, p, cmd)? else { return Ok(None) };
    let planes = mask.planes(cmd)?;
    Ok(Some(planes.into_iter().next().ok_or_else(|| bad(cmd, "the mask has no channel to read"))?))
}

#[cfg(test)]
#[path = "calculations_gray_channel_tests.rs"]
mod calculations_gray_channel_tests;
