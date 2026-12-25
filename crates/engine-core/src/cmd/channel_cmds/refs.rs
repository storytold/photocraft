use super::planes::{color_count, edit_mode, luminosity, tone, try_read_plane};
use super::view::{color_names, composite_name};
use super::{BlendMode, ColorMode, Document, EngineError, LayerContent, LayerId, Result, Session, Value, blend_channel, sel, to_rgba};
use photocraft_color::convert::{active_cmyk_space, with_cmyk_space};
use photocraft_raster::from_rgba_into;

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
    let is_index = |name: &str| doc.mode == ColorMode::Indexed && name.eq_ignore_ascii_case(composite_name(doc.mode));
    match v {
        Value::Number(n) => n.as_u64().map(|i| ChanRef::Alpha(i as usize)),
        Value::Object(o) => {
            if o.len() == 1
                && let Some(name) = o.get("name").and_then(Value::as_str)
            {
                return doc.channels.iter().position(|c| c.name == name).map(ChanRef::Alpha);
            }
            if let Some(name) = o.get("color").and_then(Value::as_str) {
                if is_index(name) {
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
            doc.channels.iter().position(|c| c.name == *s).map(ChanRef::Alpha).or_else(|| is_index(s).then_some(ChanRef::Composite))
        }
        _ => None,
    }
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

/// Native pixel values of a layer or of the merged image over the canvas.
pub(super) fn native_pixels(doc: &Document, layer: Option<LayerId>) -> Result<(Vec<f32>, usize)> {
    let r = doc.bounds();
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    check_canvas(doc, layer)?;
    let mut px = crate::allocation::capacity(r.width() as usize * r.height() as usize * n, PURPOSE)?;
    colour_bands(doc, layer, |_, band| {
        px.extend_from_slice(band);
        Ok(())
    })?;
    Ok((px, n))
}

const PURPOSE: &str = "reading this channel source";

/// Refuses a canvas past the working budget before its colours are read, whatever tiles it stores
/// (an empty canvas can be 300000 px a side): room for the source and for its native samples, over
/// the whole canvas. Reading in bands takes less, but the commands go on to hold several planes of
/// the canvas, and not all of those can be refused.
fn check_canvas(doc: &Document, layer: Option<LayerId>) -> Result<()> {
    // A composite is RGBA. A shape layer without pixels counts the colour planes made from it.
    let source = layer.map_or(4, |id| doc.layer(id).and_then(|l| l.surface()).map_or(0, |s| s.channels()));
    let source = (source as u64).max(color_count(doc) as u64);
    let samples = source.saturating_add(doc.pixel_format().channels() as u64);
    crate::allocation::check_dense(doc.bounds(), samples.saturating_mul(4), PURPOSE)
}

/// Rows a source of this width is read in at a time: whole tiles, and few enough that a narrow
/// picture is not read as one band.
pub(super) fn source_rows(width: u32) -> i32 {
    photocraft_compose::band_rows_for(width, 0).min(1024)
}

/// Reads a layer or the merged image over the canvas in bands of whole rows, top to bottom: `sink`
/// gets the index of the band's first pixel and its native samples (interleaved, as
/// [`native_pixels`] gives them). Only one band is held at a time, and a buffer that can't be had
/// is an error rather than the end of the process.
fn colour_bands(doc: &Document, layer: Option<LayerId>, mut sink: impl FnMut(usize, &[f32]) -> Result<()>) -> Result<()> {
    let r = doc.bounds();
    if r.is_empty() {
        return Ok(());
    }
    let fmt = doc.pixel_format();
    let w = r.width() as usize;
    let mut native = Vec::new();
    let Some(id) = layer else {
        return photocraft_compose::try_render_bands(doc, r, source_rows(r.width()), |band| {
            let first = (band.rect.y0 - r.y0) as usize * w;
            sink(first, encode_band(&mut native, &fmt, w, band.px.len(), |i| band.px[i])?)
        })
        .map_err(|e| match e {
            photocraft_compose::RenderBandsError::Allocation(e) => crate::allocation::error(PURPOSE, &e.to_string()),
            photocraft_compose::RenderBandsError::Sink(e) => e,
        });
    };
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let shape;
    let s = match (l.surface(), &l.content) {
        (Some(s), _) => s,
        (None, LayerContent::Shape(sh)) => {
            shape = photocraft_compose::shape_paint::render_shape(doc, sh, fmt, r);
            &shape
        }
        _ => return Err(EngineError::Other(format!("layer \"{}\" has no pixels", l.name))),
    };
    let (sf, sn) = (s.format(), s.channels());
    let rows = source_rows(r.width());
    let mut raw = crate::allocation::filled(w * rows.min(r.height() as i32) as usize * sn, 0.0f32, PURPOSE)?;
    let mut y = r.y0;
    while y < r.y1 {
        let band = photocraft_geom::Rect::new(r.x0, y, r.x1, y.saturating_add(rows).min(r.y1));
        let (first, len) = ((y - r.y0) as usize * w, w * band.height() as usize);
        let raw = raw.get_mut(..len * sn).unwrap_or_default();
        // The read leaves missing tiles alone, so the band before would show through them.
        raw.fill(0.0);
        s.read_samples_into(band, raw);
        if sf == fmt {
            sink(first, raw)?;
        } else {
            sink(first, encode_band(&mut native, &fmt, w, len, |i| to_rgba(&sf, &raw[i * sn..][..sn]))?)?;
        }
        y = band.y1;
    }
    Ok(())
}

/// `len` pixels in rows of `w`, `rgba` giving each, as samples of `fmt` in `native` (grown once and
/// reused by the later bands).
fn encode_band<'a>(
    native: &'a mut Vec<f32>,
    fmt: &photocraft_color::PixelFormat,
    w: usize,
    len: usize,
    rgba: impl Fn(usize) -> [f32; 4] + Sync,
) -> Result<&'a [f32]> {
    use rayon::prelude::*;
    let n = fmt.channels();
    if native.len() < len * n {
        *native = crate::allocation::filled(len * n, 0.0f32, PURPOSE)?;
    }
    let out = native.get_mut(..len * n).unwrap_or_default();
    // The CMYK space belongs to a thread, so the workers enter this one's.
    let space = active_cmyk_space();
    out.par_chunks_mut(w * n).enumerate().for_each(|(row, out)| {
        with_cmyk_space(space.as_ref(), || {
            for (x, out) in out.chunks_exact_mut(n).enumerate() {
                from_rgba_into(fmt, rgba(row * w + x), out);
            }
        });
    });
    Ok(out)
}

/// One plane made from the native samples of a layer or of the merged image: `row` turns a row of
/// them (interleaved, `n` per pixel) into the plane's values.
pub(super) fn colour_plane(doc: &Document, layer: Option<LayerId>, row: impl Fn(&[f32], usize, &mut [f32]) -> Result<()> + Sync) -> Result<Vec<f32>> {
    use rayon::prelude::*;
    let r = doc.bounds();
    let (n, w) = (doc.pixel_format().channels(), (r.width() as usize).max(1));
    check_canvas(doc, layer)?;
    let space = active_cmyk_space();
    let mut plane = crate::allocation::filled(r.width() as usize * r.height() as usize, 0.0f32, PURPOSE)?;
    colour_bands(doc, layer, |first, px| {
        let out = plane.get_mut(first..first + px.len() / n).unwrap_or_default();
        out.par_chunks_mut(w).zip(px.par_chunks(w * n)).try_for_each(|(out, px)| with_cmyk_space(space.as_ref(), || row(px, n, out)))
    })?;
    Ok(plane)
}

/// `"layer"` param of a source: a layer id, a layer name (the topmost of that name, as a loaded
/// Photoshop action refers to it), `{"name":"merged"}` for a literal name, `{"background":true}`,
/// or `"merged"` (default).
/// An unknown name or a missing requested Background is an error.
fn source_layer(doc: &Document, p: &Value, cmd: &str) -> Result<Option<LayerId>> {
    let name = match p.get("layer") {
        Some(Value::Number(n)) => return Ok(n.as_u64().map(LayerId)),
        Some(v) if *v == serde_json::json!({"background": true}) => {
            return doc.background().map(|l| Some(l.id)).ok_or_else(|| bad(cmd, "the source document has no Background layer"));
        }
        Some(Value::Object(selector)) => selector
            .get("name")
            .filter(|_| selector.len() == 1)
            .and_then(Value::as_str)
            .ok_or_else(|| bad(cmd, "a source layer selector must be {\"background\":true} or {\"name\":\"layer name\"}"))?,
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

/// Planes of channel `r` from document `doc` (`layer` = None: merged). A composite gives one
/// plane per colour channel; everything else gives one plane.
fn ref_planes(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef) -> Result<Vec<Vec<f32>>> {
    use rayon::prelude::*;
    let area = doc.bounds();
    let colors = color_count(doc);
    if matches!(r, ChanRef::Composite | ChanRef::Color(_)) {
        // The native samples with the colour planes, and the toned plane of one channel.
        let toned = u64::from(matches!(r, ChanRef::Color(_)));
        let samples = (doc.pixel_format().channels() as u64).saturating_add(colors as u64).saturating_add(toned);
        crate::allocation::check_dense(area, samples.saturating_mul(4), PURPOSE)?;
    }
    Ok(match r {
        ChanRef::Color(k) if k >= colors => return Err(EngineError::Other(format!("no colour channel {k}"))),
        ChanRef::Color(k) => {
            let mode = edit_mode(doc);
            vec![colour_plane(doc, layer, |px, n, out| {
                out.iter_mut().zip(px.chunks_exact(n)).for_each(|(o, p)| *o = tone(mode, p[k]));
                Ok(())
            })?]
        }
        ChanRef::Composite => {
            check_canvas(doc, layer)?;
            let len = area.width() as usize * area.height() as usize;
            let mut planes = (0..colors).map(|_| crate::allocation::filled(len, 0.0f32, PURPOSE)).collect::<Result<Vec<_>>>()?;
            let n = doc.pixel_format().channels();
            colour_bands(doc, layer, |first, px| {
                planes.par_iter_mut().enumerate().for_each(|(c, plane)| {
                    plane.iter_mut().skip(first).zip(px.chunks_exact(n)).for_each(|(o, p)| *o = p[c]);
                });
                Ok(())
            })?;
            planes
        }
        ChanRef::Alpha(i) => {
            let ch = doc.channels.get(i).ok_or_else(|| EngineError::Other(format!("no alpha channel {i}")))?;
            let mut plane = try_read_plane(&ch.surface, area, PURPOSE)?;
            // A spot channel stores ink (1 = solid) but reads as its tone, as in Photoshop.
            if ch.spot.is_some() {
                plane.iter_mut().for_each(|v| *v = 1.0 - *v);
            }
            vec![plane]
        }
        ChanRef::QuickMask => {
            vec![try_read_plane(&doc.quick_mask.as_ref().ok_or_else(|| EngineError::Other("not in Quick Mask mode".into()))?.surface, area, PURPOSE)?]
        }
        ChanRef::Selection => vec![sel::try_mask_from_surface(doc.selection.as_ref(), area)?],
        ChanRef::Transparency => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("transparency needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            match l.surface() {
                Some(s) => {
                    let mut px = vec![[0.0f32; 4]; area.width() as usize * area.height() as usize];
                    s.read_rgba_into(area, &mut px);
                    vec![px.iter().map(|p| p[3]).collect()]
                }
                // A shape can have no pixel cache yet (for example after loading a document).
                // Use its existing renderer rather than treating it as a canvas-wide fill.
                None => match &l.content {
                    LayerContent::Shape(shape) => vec![
                        photocraft_vector::CompiledShape::new(shape, photocraft_vector::DEFAULT_TOLERANCE, area)
                            .render_rgba(area)
                            .into_iter()
                            .map(|p| p[3])
                            .collect(),
                    ],
                    // Groups, adjustment and fill layers cover the whole canvas.
                    _ => vec![vec![1.0; area.width() as usize * area.height() as usize]],
                },
            }
        }
        ChanRef::LayerMask => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("layer mask needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let m = l.mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no mask", l.name)))?;
            vec![try_read_plane(&m.surface, area, PURPOSE)?]
        }
        ChanRef::VectorMask => {
            let id = layer.or(active).ok_or_else(|| EngineError::Other("vector mask needs a layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let m = l.vector_mask.as_ref().ok_or_else(|| EngineError::Other(format!("layer \"{}\" has no vector mask", l.name)))?;
            // The path's shape, whether or not the mask is enabled (as Photoshop loads it).
            let shape = photocraft_doc::VectorMask { enabled: true, density: 1.0, feather: 0.0, ..m.clone() };
            vec![photocraft_vector::vector_mask_values(&shape, area)]
        }
    })
}

/// One grayscale plane (composites reduce to Gray, as in Calculations).
pub(super) fn gray_plane(doc: &Document, layer: Option<LayerId>, active: Option<LayerId>, r: ChanRef) -> Result<Vec<f32>> {
    let colors = color_count(doc);
    if r != ChanRef::Composite || colors == 1 {
        return Ok(ref_planes(doc, layer, active, r)?.pop().unwrap_or_default());
    }
    let fmt = doc.pixel_format();
    // This CMS transform matches the measured default sRGB/RGB8 Gray values (#14512).
    // Other profiles, depths and modes are unmeasured and must keep their existing conversion.
    if fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8 && colors == 3 {
        use craft_cms::{Builtin, TransformOptions};

        let profile = crate::color_cmds::document_profile(doc);
        if profile.same_bytes(Builtin::Srgb.profile()) {
            let error = |e| EngineError::Other(format!("RGB to Gray conversion failed: {e}"));
            let transform = craft_cms::cached(&profile, Builtin::GrayGamma22.profile(), TransformOptions::default()).map_err(error)?;
            return colour_plane(doc, layer, |px, n, out| {
                let mut gray = [0.0; 16];
                for (o, p) in out.iter_mut().zip(px.chunks_exact(n)) {
                    transform.eval(&p[..3], &mut gray).map_err(error)?;
                    *o = gray[0];
                }
                Ok(())
            });
        }
    }
    colour_plane(doc, layer, |px, n, out| {
        let mut opaque = vec![0.0f32; n];
        for (o, p) in out.iter_mut().zip(px.chunks_exact(n)) {
            opaque.copy_from_slice(p);
            if fmt.alpha {
                opaque[colors] = 1.0;
            }
            *o = luminosity(to_rgba(&fmt, &opaque));
        }
        Ok(())
    })
}

/// A source spec `{document?, layer?, channel, invert?}`, reduced to planes over the canvas of
/// the active document (sizes must match, as in Photoshop).
pub(super) fn source(s: &Session, p: &Value, cmd: &str, gray: bool) -> Result<Vec<Vec<f32>>> {
    resolve_source(s, p, cmd, gray)?.planes(cmd)
}

/// A source spec checked and resolved against the session, ready to read on any thread: the
/// cheap part of [`source`]. Reading its pixels ([`ResolvedSource::planes`]) renders composites
/// and walks whole channels, which on a large document takes seconds, so a background job calls
/// [`resolve_source`] on the UI thread and [`ResolvedSource::planes`] on its worker.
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
    let layer = source_layer(&st.doc, p, cmd)?;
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

impl ResolvedSource {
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

    /// One plane made from the composite's native samples, as [`colour_plane`] does.
    pub(super) fn composite_plane(&self, row: impl Fn(&[f32], usize, &mut [f32]) -> Result<()> + Sync) -> Result<Vec<f32>> {
        colour_plane(&self.doc, self.layer, row)
    }

    /// The source's planes over its document's canvas (the heavy part of [`source`]).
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

// ---------------------------------------------------------------------------------------------
// Blending (Apply Image / Calculations)

/// Apply Image / Calculations blending: the separable layer modes, Darker Color and Lighter Color,
/// plus Add and Subtract with scale and offset.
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

pub(super) fn mask_plane(s: &Session, p: &Value, cmd: &str) -> Result<Option<Vec<f32>>> {
    match source_spec(p, "mask", "mask") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(m) if m.get("channel").is_none_or(|c| c == "none") => Ok(None),
        Some(m) => {
            // Apply Image ignores a mask from a document of another size (#14506).
            let size = s.documents().get(doc_index(s, &m, "document")?).map(|d| d.doc.size);
            if cmd == "image.applyImage" && size != s.active().map(|d| d.doc.size) {
                return Ok(None);
            }
            let planes = resolve_source_as(s, &m, cmd, true, false)?.planes(cmd)?;
            Ok(Some(planes.into_iter().next().ok_or_else(|| bad(cmd, "the mask has no channel to read"))?))
        }
    }
}

#[cfg(test)]
#[path = "channel_source_bands_tests.rs"]
mod channel_source_bands_tests;

#[cfg(test)]
#[path = "calculations_gray_channel_tests.rs"]
mod calculations_gray_channel_tests;
