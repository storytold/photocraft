use super::manage::{color_value, indicates_param, opacity_param};
use super::planes::{channel_format, next_alpha_name, plane_surface, read_plane};
use super::refs::{ChanRef, ResolvedSource, bad, doc_index, parse_ref, resolve_source, source_layer};
use super::view::{ChannelTarget, QuickMaskOptions};
use super::{
    AlphaChannel, ColorIndicates, ColorMode, Document, EngineError, PixelFormat, Rect, Result, SelectionMode, Session, Surface, Value, json, operation, sel,
};
use crate::color_cmds::{ColorExt, cms_err, document_profile};
use craft_cms::TransformOptions;
use photocraft_doc::LayerMask;

/// The most characters of a name typed in Save Selection that the channel keeps.
pub(crate) const MAX_CHANNEL_NAME: usize = 255;

/// Whether a typed name is exactly an automatic one, "Alpha <number>", which a new channel does not
/// keep (#31819). A number with leading zeros stays as typed.
fn is_automatic_name(name: &str) -> bool {
    name.strip_prefix("Alpha ").is_some_and(|n| n == "0" || (!n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())))
}

pub(super) fn save_selection(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "select.saveSelection";
    let op = p.get("operation").and_then(Value::as_str).unwrap_or("new").to_string();
    if !matches!(op.as_str(), "new" | "replace" | "add" | "subtract" | "intersect") {
        return Err(bad(cmd, format!("unknown operation `{op}`")));
    }
    let di = match destination_document(s, p)? {
        Some(di) => di,
        None => return save_to_new_document(s, p, &op),
    };
    let src = s.active().ok_or(EngineError::NoDocument)?;
    let area = src.doc.bounds();
    let selection = sel::mask_from_surface(src.doc.selection.as_ref(), area);
    let deep = src.doc.selection.as_ref().is_some_and(|mask| mask.format().sample != photocraft_color::SampleType::U8);
    if s.documents()[di].doc.size != src.doc.size {
        return Err(bad(cmd, "the destination document must have the same size"));
    }
    let channel = p.get("channel").cloned().unwrap_or(Value::Null);
    // As typed, spaces included, but no longer than the reference application keeps it (#31820).
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).map(|n| n.chars().take(MAX_CHANNEL_NAME).collect::<String>());
    let indicates = indicates_param(p.get("indicates"));
    let color = color_value(cmd, p, "color")?;
    let opacity = opacity_param(p);
    let prev = s.active_index();
    // The active layer's mask (#31817), before anything is changed.
    let to_mask = channel.is_string() && s.documents().get(di).is_some_and(|st| parse_ref(&channel, &st.doc) == Some(ChanRef::LayerMask));
    if to_mask {
        if prev != Some(di) {
            return Err(bad(cmd, "`channel` \"mask\" is the active layer's mask: another document has none to save into"));
        }
        return save_to_layer_mask(s, &op, &selection, deep, di);
    }
    let used = s.use_order();
    s.set_active(di);
    let r = s.edit("Save Selection", |doc, _| {
        let fmt = channel_format(doc);
        let existing = match &channel {
            Value::Null => None,
            Value::String(x) if x == "new" => None,
            v => match parse_ref(v, doc) {
                Some(ChanRef::Alpha(i)) if i < doc.channels.len() => Some(i),
                _ => return Err(bad(cmd, "`channel` must be \"new\" or an existing alpha channel")),
            },
        };
        match (existing, op.as_str()) {
            (None, _) | (_, "new") => {
                super::limit::admit_channel(doc)?;
                let name = name.clone().filter(|n| !is_automatic_name(n)).unwrap_or_else(|| next_alpha_name(doc, "Alpha"));
                let mut ch = AlphaChannel::new(name, Surface::new(fmt));
                if let Some(v) = indicates {
                    ch.indicates = v;
                }
                if let Some(c) = color {
                    ch.color = c;
                }
                if let Some(o) = opacity {
                    ch.opacity = o;
                }
                // A Selected Areas channel is black where selected (#17641).
                ch.surface = if ch.indicates == ColorIndicates::SelectedAreas {
                    let vals: Vec<f32> = selection.iter().map(|v| ch.selection_strength(*v)).collect();
                    plane_surface(&vals, area, fmt)
                } else {
                    plane_surface(&selection, area, fmt)
                };
                doc.channels.push(ch);
                Ok(doc.channels.len() - 1)
            }
            (Some(i), op) => {
                // Combine selection strengths; a Selected Areas channel stores them inverted (#17641).
                let ch = &doc.channels[i];
                let old: Vec<f32> = read_plane(&ch.surface, area).into_iter().map(|v| ch.selection_strength(v)).collect();
                // The channel arithmetic of Load Selection (#31815). Not measured, so as before: a spot channel, and a
                // selection of more than 8 bits in an 8-bit channel.
                let measured = ch.spot.is_none() && !(deep && fmt.sample == photocraft_color::SampleType::U8);
                let combine = combine_strengths(op, measured);
                let vals: Vec<f32> = old.iter().zip(&selection).map(|(a, b)| ch.selection_strength(combine(*a, *b))).collect();
                doc.channels[i].surface = plane_surface(&vals, area, fmt);
                if let Some(n) = &name {
                    doc.channels[i].name = n.clone();
                }
                Ok(i)
            }
        }
    });
    if let Some(i) = prev {
        s.set_active(i);
    }
    s.restore_use_order(used);
    let i = r?;
    let name = s.documents()[di].doc.channels[i].name.clone();
    Ok(json!({ "channel": i, "name": name, "document": di }))
}

/// How `operation` combines what a channel or mask holds (the first value) with the selection (the second). `measured`
/// picks the arithmetic of Load Selection (#31815); the other is the larger, the difference and the smaller of both.
fn combine_strengths(operation: &str, measured: bool) -> fn(f32, f32) -> f32 {
    match (operation, measured) {
        ("add", true) => |a, b| a + b - a * b,
        ("subtract", true) => |a, b| a * (1.0 - b),
        ("intersect", true) => |a, b| a * b,
        ("add", false) => f32::max,
        ("subtract", false) => |a, b| (a - b).max(0.0),
        ("intersect", false) => f32::min,
        _ => |_, b| b,
    }
}

/// Where `select.saveSelection` saves: the index of an open document (the active one when `document` is not given),
/// or `None` for `"new"`, a new document (#31818). Any other value is refused, so nothing is saved into the active
/// document by mistake.
fn destination_document(s: &Session, p: &Value) -> Result<Option<usize>> {
    let cmd = "select.saveSelection";
    let not_understood = || bad(cmd, "`document` must be the index of an open document or \"new\"");
    match p.get("document") {
        None | Some(Value::Null) => s.active_index().map(Some).ok_or(EngineError::NoDocument),
        Some(Value::String(x)) if x == "new" => Ok(None),
        Some(v @ Value::Number(_)) => {
            let whole = v.as_u64().or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0 && *f < 9.0e15).map(|f| f as u64));
            let i = whole.ok_or_else(not_understood)?;
            match usize::try_from(i) {
                Ok(i) if i < s.documents().len() => Ok(Some(i)),
                _ => Err(EngineError::Other(format!("no open document {i}"))),
            }
        }
        Some(_) => Err(not_understood()),
    }
}

/// Save Selection with Document: New (#31818), as measured in the reference application: a new Multichannel document
/// "Untitled-N" of the source's size, resolution and depth whose one channel, named as typed or else "Alpha 1", is
/// the selection. It becomes the active document, is unsaved, and its first history state is "Save Selection". The
/// source keeps its selection and gets no channel and no history step. A new document has no channel to replace or
/// combine with, so only `channel` "new" and `operation` "new" are taken.
fn save_to_new_document(s: &mut Session, p: &Value, op: &str) -> Result<Value> {
    let cmd = "select.saveSelection";
    match p.get("channel") {
        None | Some(Value::Null) => {}
        Some(Value::String(c)) if c == "new" => {}
        Some(_) => return Err(bad(cmd, "a new document has no channel to save into: `channel` must be \"new\"")),
    }
    if op != "new" {
        return Err(bad(cmd, format!("a new document has no channel to {op}: `operation` must be \"new\"")));
    }
    let src = s.active().ok_or(EngineError::NoDocument)?;
    let like = src.doc.clone();
    let plane = sel::mask_from_surface(like.selection.as_ref(), like.bounds());
    // The name rules of a new channel: as typed, cut at the limit (#31820); blank or an automatic name is "Alpha 1" (#31819).
    let typed = p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).map(|n| n.chars().take(MAX_CHANNEL_NAME).collect::<String>());
    let doc_name = crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    let mut doc = super::manage::multichannel_document(&doc_name, &like, &plane);
    if let (Some(channel), Some(name)) = (doc.channels.first_mut(), typed.filter(|n| !is_automatic_name(n))) {
        channel.name = name;
    }
    let name = doc.channels.first().map(|c| c.name.clone()).unwrap_or_default();
    let di = s.add_unsaved_document(doc);
    if let Some(st) = s.active_mut() {
        st.history.set_current_label("Save Selection");
    }
    Ok(json!({ "channel": 0, "name": name, "document": di }))
}

/// Save Selection into the active layer's mask (#31817), as measured in the reference application. A layer without
/// a mask gets a linked one that is the selection, whatever the operation; a mask it has is replaced by the selection
/// (`new` and `replace`) or combined with it the way an alpha channel is (#31815). A fully locked layer takes it too.
/// The selection stays, and so does what is targeted. Not measured, so refused as before: no active layer, the
/// Background, an artboard and a layer with a vector mask.
fn save_to_layer_mask(s: &mut Session, op: &str, selection: &[f32], deep: bool, di: usize) -> Result<Value> {
    let cmd = "select.saveSelection";
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let refused =
        || bad(cmd, "`channel` \"mask\" needs an active layer that can take a layer mask (not the Background, an artboard or a layer with a vector mask)");
    let id = st.active_layer.ok_or_else(refused)?;
    let layer = st.doc.layer(id).ok_or_else(refused)?;
    if st.doc.is_background(id) || layer.artboard().is_some() || layer.vector_mask.is_some() {
        return Err(refused());
    }
    let label = format!("{} Mask", layer.name);
    s.edit("Save Selection", |doc, _| {
        let area = doc.bounds();
        let depth = doc.depth;
        let fresh = doc.selection.as_ref().map_or_else(|| plane_surface(selection, area, PixelFormat::GRAY8), Surface::clone);
        let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let mask = match (&layer.mask, op) {
            (None, _) => LayerMask { surface: fresh, ..LayerMask::reveal_all() },
            // A new surface, so the mask's bounds are the selection's.
            (Some(mask), "new" | "replace") => LayerMask { surface: fresh, ..mask.clone() },
            (Some(mask), op) => {
                let measured = !(deep && mask.surface.format().sample == photocraft_color::SampleType::U8);
                let combine = combine_strengths(op, measured);
                let vals: Vec<f32> = read_plane(&mask.surface, area).iter().zip(selection).map(|(a, b)| combine(*a, *b).clamp(0.0, 1.0)).collect();
                // Only the canvas is combined: what the mask holds beyond it stays.
                let mut surface = mask.surface.clone();
                if surface.channels() == 1 {
                    surface.write_region(area, &vals);
                } else {
                    surface = plane_surface(&vals, area, PixelFormat::GRAY8);
                }
                LayerMask { surface, ..mask.clone() }
            }
        };
        let mask = crate::commands::mask_at_depth(mask, depth)?;
        // A Pattern Fill's tiles stay where they are when its mask changes (#19912).
        let anchor = crate::pattern_cmds::fill_anchor(doc, id);
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.mask = Some(mask);
        crate::pattern_cmds::keep_tiles_in_place(doc, id, anchor);
        Ok(())
    })?;
    Ok(json!({ "channel": "mask", "layer": id.0, "name": label, "document": di }))
}

/// The Load Selection dialog omits the layer id and uses one name for every operation.
/// Layers panel gestures include an id and keep their thumbnail-specific names (#16786).
fn load_label(doc: &Document, p: &Value) -> &'static str {
    let channel = p.get("channel").and_then(|v| parse_ref(v, doc));
    let layer = p.get("layer").and_then(Value::as_u64).and_then(|id| doc.layer(super::LayerId(id)));
    match (channel, layer) {
        (Some(ChanRef::Transparency), Some(l)) if matches!(l.content, super::LayerContent::Shape(_)) => "Selection Change",
        (Some(ChanRef::Transparency), Some(l)) if l.is_group() => "Load Transparency",
        (Some(ChanRef::VectorMask), Some(l)) if l.vector_mask.is_some() => "Selection Change",
        _ => "Load Selection",
    }
}

/// The composite of an RGB document as a luminosity selection, as Photoshop builds one: the composite converted
/// from the document's profile into the working gray (Edit › Color Settings › Gray) with the Color Settings
/// conversion options. The working gray decides how much each tone is selected: with Gray Gamma 2.2 (Adobe RGB's
/// tone curve) a middle grey loads about half selected, with a dot gain gray clearly less, and the 50 % ants move
/// with it. `None` for any other channel or document mode, which loads its values as before. Source: Greg Benz,
/// "How to optimize your gray working space for better luminosity masks" (gregbenzphotography.com).
///
/// Resolved on the calling thread (it needs the session's colour settings); [`Luminosity::gray`] reads and
/// converts the pixels, on a job's worker.
fn composite_luminosity(s: &Session, p: &Value, cmd: &str) -> Result<Option<Luminosity>> {
    let di = doc_index(s, p, "document")?;
    let Some(doc) = s.documents().get(di).map(|st| &st.doc) else { return Ok(None) };
    if doc.mode != ColorMode::Rgb || p.get("channel").and_then(|v| parse_ref(v, doc)) != Some(ChanRef::Composite) {
        return Ok(None);
    }
    // Invert applies to the gray, after the conversion, not to each colour plane.
    let mut plain = p.clone();
    if let Some(m) = plain.as_object_mut() {
        m.remove("invert");
    }
    let src = resolve_source(s, &plain, cmd, false)?;
    let color = s.color();
    let options = TransformOptions { intent: color.settings.intent(), bpc: color.settings.bpc, ..TransformOptions::default() };
    let transform = craft_cms::cached(&document_profile(doc), &color.working(ColorMode::Grayscale), options).map_err(cms_err)?;
    Ok(Some(Luminosity { src, transform, invert: p.get("invert").and_then(Value::as_bool).unwrap_or(false) }))
}

/// A composite luminosity load, resolved by [`composite_luminosity`].
struct Luminosity {
    src: ResolvedSource,
    transform: std::sync::Arc<craft_cms::Transform>,
    invert: bool,
}

impl Luminosity {
    /// The luminosity plane; `None` when the composite did not read as three planes (the caller
    /// then loads the channel's values).
    fn gray(&self, cmd: &str) -> Result<Option<Vec<f32>>> {
        // Pixels converted per call, so the interleaved RGB copy stays small.
        const BAND: usize = 1 << 16;
        let planes = self.src.planes(cmd)?;
        let [red, green, blue] = planes.as_slice() else { return Ok(None) };
        let mut gray = vec![0.0f32; red.len()];
        let mut rgb = Vec::with_capacity(BAND * 3);
        for (((out, r), g), b) in gray.chunks_mut(BAND).zip(red.chunks(BAND)).zip(green.chunks(BAND)).zip(blue.chunks(BAND)) {
            rgb.clear();
            rgb.extend(r.iter().zip(g).zip(b).flat_map(|((&r, &g), &b)| [r, g, b]));
            self.transform.convert_f32(&rgb, 3, out, 1, false).map_err(cms_err)?;
        }
        if self.invert {
            gray.iter_mut().for_each(|v| *v = 1.0 - *v);
        }
        Ok(Some(gray))
    }
}

pub(super) fn load_selection(s: &mut Session, p: &Value) -> Result<Value> {
    load_channel(s, p, false)
}

/// [`load_selection`]. The result says when the selection has no pixel more than half selected
/// (`noPixelsAbove50Percent`, #29168); with `always_report`, for the keys that load a channel, it always has the field,
/// also true when nothing is selected (#18436).
pub(super) fn load_channel(s: &mut Session, p: &Value, always_report: bool) -> Result<Value> {
    let cmd = "select.loadSelection";
    let mode = match operation(p, "operation") {
        "new" | "replace" => SelectionMode::Replace,
        "add" => SelectionMode::Add,
        "subtract" => SelectionMode::Subtract,
        "intersect" => SelectionMode::Intersect,
        other => return Err(bad(cmd, format!("unknown operation `{other}`"))),
    };
    if p.get("channel").is_none() {
        return Err(bad(cmd, "missing `channel`"));
    }
    // Loading "the target" has no single channel to load while every ink is targeted (#19850).
    if p.get("channel").and_then(Value::as_str) == Some("targeted") || p.get("channel") == Some(&json!({"targeted": true})) {
        s.documents()[doc_index(s, p, "document")?].channel_view.refuse_all_inks(cmd)?;
    }
    // `"targeted"`: the Channels panel's target, as a Photoshop action's "load the target
    // channel" step records it.
    let mut targeted = p.clone();
    if p.get("channel").and_then(Value::as_str) == Some("targeted") {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        targeted["channel"] = match st.channel_view.target {
            ChannelTarget::Composite => json!("composite"),
            ChannelTarget::Color(k) => json!({ "color": k }),
            ChannelTarget::Alpha(i) => json!(i),
            ChannelTarget::LayerMask => json!("mask"),
            ChannelTarget::VectorMask => json!("vectorMask"),
        };
    }
    let p = &targeted;
    // Resolve (and report bad params) now; read the pixels in the job below. An RGB composite
    // loads its luminosity in the working gray; other channels (colour channels, alphas, masks)
    // load their values, as ⌘-clicking them does.
    let luminosity = composite_luminosity(s, p, cmd)?;
    // Before the source's size check: a group has nothing to load, whatever its document's canvas.
    if let Some(group) = group_transparency(s, p, cmd)? {
        let selected = s.active().is_some_and(|st| st.doc.selection.is_some());
        let reason = format!("\"{group}\" is a group: it has no pixels of its own to load as a selection");
        return Ok(json!({ "selected": selected, "loaded": false, "reason": reason }));
    }
    let src = resolve_source(s, p, cmd, true)?;
    // A Selected Areas alpha stores the gray it shows, black where selected (#17641). The
    // conversion is its own inverse, so it commutes with `invert`.
    let source = &s.documents()[doc_index(s, p, "document")?];
    // `{"targeted": true}` reaches `resolve_source` unresolved; it reads the source document's target.
    let alpha = match p.get("channel") {
        Some(v) if *v == json!({"targeted": true}) => match source.channel_view.target {
            ChannelTarget::Alpha(i) => Some(i),
            _ => None,
        },
        Some(v) => match parse_ref(v, &source.doc) {
            Some(ChanRef::Alpha(i)) => Some(i),
            _ => None,
        },
        None => None,
    };
    let source_doc = source.doc.clone();
    let target = s.active().ok_or(EngineError::NoDocument)?;
    let label = load_label(&target.doc, p);
    // Reading the channel renders composites and walks whole planes: seconds on a large
    // document. Run on the UI thread, that froze the window long enough for the Wayland
    // compositor to drop the connection ("Broken pipe"), which closed PhotoCraft with all its
    // documents. As a job it runs on a worker while the window keeps drawing. The target is
    // locked meanwhile, so the selection captured here is still current when the result lands.
    let (old, area) = (target.doc.selection.clone(), target.doc.bounds());
    // Loading into no selection starts one, including Subtract and Intersect thumbnail clicks.
    // A stored selection (even a full tileless surface) keeps its original channel arithmetic.
    let mode = if old.is_none() && matches!(mode, SelectionMode::Subtract | SelectionMode::Intersect) { SelectionMode::Replace } else { mode };
    // Add and Subtract keep the old selection outside the band, while the full-canvas path
    // keeps only the canvas: take the band path only when that is the same thing (the old
    // selection lies within the canvas, as it does unless a transform moved it past an edge,
    // and is unselected where it has no tiles).
    let keeps_outside = matches!(mode, SelectionMode::Add | SelectionMode::Subtract);
    // An imported selection may not be GRAY8: the full-canvas path quantizes it as before.
    let band_matches = !keeps_outside
        || old.as_ref().is_none_or(|m| {
            m.format() == PixelFormat::GRAY8 && m.default_pixel().first().is_none_or(|v| *v == 0.0) && m.content_bounds().intersect(&area) == m.content_bounds()
        });
    let label_owned = label.to_string();
    // Nothing more than half selected: the reference application warns that the edges won't show, after
    // recording the step (#18436); the shell shows that warning. This walks the mask, so the job does it.
    let with_weak = move |selection: Option<Surface>| {
        let weak = selection.as_ref().is_none_or(|mask| crate::cmd::table::core::select_menu::no_pixels_above_half(mask, area));
        (selection, weak)
    };
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.progress(0.0, "Reading channel");
            // A layer's transparency (⌘-click its thumbnail): only the part the layer covers,
            // combined as a band, never a canvas-sized plane (see `transparency_band`). Neither
            // the luminosity nor an alpha's strength applies to a transparency source.
            if let Some((band, plane)) = band_matches.then(|| src.transparency_band(&|| ctx.cancelled())).flatten() {
                ctx.check()?;
                ctx.progress(0.5, "Making selection");
                return Ok(with_weak(sel::combine_band_scaled(old.as_ref(), &plane, band, mode)));
            }
            // Combining an empty mask with a selection that is there is not measured: it keeps its values.
            if (old.is_none() || mode == SelectionMode::Replace) && src.is_empty_vector_mask() {
                let whole = vec![1.0; area.width() as usize * area.height() as usize];
                return Ok(with_weak(sel::combine_scaled(old.as_ref(), &whole, area, mode)));
            }
            let mut plane = match luminosity.map(|l| l.gray(cmd)).transpose()?.flatten() {
                Some(plane) => plane,
                None => src.planes(cmd)?.into_iter().next().ok_or_else(|| bad(cmd, "the channel has no pixels"))?,
            };
            if let Some(ch) = alpha.and_then(|i| source_doc.channels.get(i)) {
                plane.iter_mut().for_each(|v| *v = ch.selection_strength(*v));
            }
            ctx.check()?;
            ctx.progress(0.5, "Making selection");
            // A loaded channel meets the selection with channel arithmetic (multiply, screen), as the
            // reference application combines one: ⌘⇧⌥-clicking the composite again narrows a luminosity
            // selection to brighter tones each time (lights, brighter lights, … up to the pure whites),
            // where min / max would leave it unchanged.
            Ok(with_weak(sel::combine_scaled(old.as_ref(), &plane, area, mode)))
        },
        move |s, (selection, weak)| {
            let selected = s.edit(&label_owned, |doc, _| {
                doc.selection = selection;
                Ok(doc.selection.is_some())
            })?;
            Ok(if always_report || (weak && selected) {
                json!({ "selected": selected, "noPixelsAbove50Percent": weak })
            } else {
                json!({ "selected": selected })
            })
        },
    )
}

/// The group's name when `p` loads a group's transparency. A group has no pixels of its own (#17050), so that loads
/// nothing: the selection and the history stay as they were and the result says why (`"loaded": false`), as Ctrl+click
/// on its folder icon in the Layers panel does nothing (#16785). It isn't an error, so an Action step that loads it
/// plays on. The source layer is resolved as [`resolve_source`] resolves it: `layer` by id, name or `{"background": true}`,
/// else the active layer; the merged transparency (`"layer": "merged"`) isn't a group's. Artboards, which weren't
/// measured, load as before.
fn group_transparency(s: &Session, p: &Value, cmd: &str) -> Result<Option<String>> {
    let st = &s.documents()[doc_index(s, p, "document")?];
    let transparency = matches!(p.get("channel").and_then(|v| parse_ref(v, &st.doc)), Some(ChanRef::Transparency));
    if !transparency || p.get("layer").is_some_and(|v| v == "merged") {
        return Ok(None);
    }
    let layer = source_layer(&st.doc, p, cmd)?.or(st.active_layer).and_then(|id| st.doc.layer(id));
    Ok(layer.filter(|l| l.is_group() && l.artboard().is_none()).map(|l| l.name.clone()))
}

/// Whether `select.loadSelection` with `p` changes nothing because its source is the transparency of a group that isn't
/// an artboard, so that a floating selection needn't drop for it. A source that doesn't resolve is the command's own error to report.
pub(crate) fn loads_nothing(s: &Session, p: &Value) -> bool {
    matches!(group_transparency(s, p, "select.loadSelection"), Ok(Some(_)))
}

// ---------------------------------------------------------------------------------------------
// Quick Mask

pub const BITMAP_QUICK_MASK_REFUSAL: &str = "Quick Mask requires channels, and Bitmap documents have none.";

/// Refuse entry before a floating selection drops. The command stays enabled so it can show the alert.
pub(crate) fn admit_quick_mask(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "select.editInQuickMaskMode"
        && p.get("on").and_then(Value::as_bool).unwrap_or(true)
        && s.active().is_some_and(|st| st.doc.mode == ColorMode::Bitmap && st.doc.quick_mask.is_none())
    {
        return Err(EngineError::Other(BITMAP_QUICK_MASK_REFUSAL.into()));
    }
    Ok(())
}

/// Quick Mask channel for the current selection: white where selected. No selection is an empty
/// mask that shows no colour: white (nothing masked, as in Photoshop) when the colour indicates
/// masked areas, black (nothing selected) when it indicates selected areas. White and "no
/// selection" are told apart by [`Document::quick_mask_unselected`].
fn quick_mask_from(doc: &Document, o: &QuickMaskOptions) -> AlphaChannel {
    let area = doc.bounds();
    let fmt = channel_format(doc);
    let surface = match &doc.selection {
        Some(s) => plane_surface(&sel::mask_from_surface(Some(s), area), area, fmt),
        None => unselected_surface(area, fmt, o.indicates),
    };
    AlphaChannel { color: o.color, opacity: o.opacity, indicates: o.indicates, ..AlphaChannel::new("Quick Mask", surface) }
}

/// The colourless, nothing-selected Quick Mask for `indicates`.
pub(super) fn unselected_surface(area: Rect, fmt: PixelFormat, indicates: ColorIndicates) -> Surface {
    let mut s = Surface::new(fmt);
    if indicates != ColorIndicates::SelectedAreas {
        s.fill_rect(area, &[1.0]);
    }
    s
}

/// Every pixel of `vals` reads as `target` on the 8-bit grid.
fn uniform(vals: &[f32], target: f32) -> bool {
    vals.iter().all(|v| (v - target).abs() <= 0.5 / 255.0)
}

/// Whether a mask of `vals` selects nothing. A 32-bit Quick Mask can hold values below zero (#28221).
pub(super) fn selects_nothing(vals: &[f32]) -> bool {
    vals.iter().all(|v| *v <= 0.5 / 255.0)
}

/// The selection a Quick Mask channel turns back into. All white is Select All, unless Quick
/// Mask was entered with no selection and the white is its untouched masked-areas start.
fn selection_from(doc: &Document, ch: &AlphaChannel) -> Option<Surface> {
    let area = doc.bounds();
    let vals = read_plane(&ch.surface, area);
    if doc.quick_mask_unselected && ch.indicates != ColorIndicates::SelectedAreas && uniform(&vals, 1.0) {
        return None;
    }
    sel::combine(None, &vals, area, SelectionMode::Replace)
}

/// Before Enter Quick Mask: whether the active pixel layer's mask is the target (its thumbnail or
/// its Channels row). The Layers panel's thumbnail target leaves the channel target on the
/// composite, so the view kept for undo names the mask. A mask shown with Alt+click keeps today's
/// behaviour (not measured), as do the pixels.
fn mask_targeted_before_quick_mask(s: &Session) -> bool {
    let Some(st) = s.active() else { return false };
    let target = st.channel_view.target;
    let mask = target == ChannelTarget::LayerMask || (target == ChannelTarget::Composite && s.tools.mask_targeted);
    let raster_with_mask =
        st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.mask.is_some() && matches!(l.content, photocraft_doc::LayerContent::Raster(_)));
    mask && raster_with_mask && crate::mask_view_cmds::current(st).is_none()
}

pub(super) fn quick_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let on = s.active().ok_or(EngineError::NoDocument)?.doc.quick_mask.is_some();
    let want = p.get("on").and_then(Value::as_bool).unwrap_or(!on);
    if want == on {
        return Ok(json!({ "quickMask": on }));
    }
    let opts = s.quick_mask_options;
    if want {
        let mut before = super::view_before_step(s);
        let mask = mask_targeted_before_quick_mask(s);
        // Entering takes the target off any mask, also of a layer that is not a pixel layer.
        let off_mask = s.active().is_some_and(|st| matches!(st.channel_view.target, ChannelTarget::LayerMask | ChannelTarget::VectorMask));
        if mask && let Some((_, view)) = before.as_mut() {
            view.target = ChannelTarget::LayerMask;
        }
        s.edit("Enter Quick Mask", |doc, _| {
            super::limit::admit_channel(doc)?;
            doc.quick_mask = Some(quick_mask_from(doc, &opts));
            doc.quick_mask_unselected = doc.selection.is_none();
            doc.selection = None;
            Ok(())
        })?;
        let mut multichannel = false;
        if let Some(st) = s.active_mut() {
            multichannel = st.doc.mode == ColorMode::Multichannel;
            let v = &mut st.channel_view;
            let ink = multichannel && matches!(v.target, ChannelTarget::Alpha(_));
            v.before_quick_mask = ink.then_some(v.target);
            v.all_inks_before_quick_mask = ink && v.all_inks;
            v.all_inks = false;
            v.target = ChannelTarget::Composite;
            v.quick_mask_hidden = false;
            v.quick_mask_inactive = false;
        }
        // Kept for every Multichannel entry, even from the composite: an ink targeted between
        // undo and redo is saved by the redo, so painting goes to the Quick Mask. Undoing the step
        // targets the layer mask again; redoing it targets the Quick Mask, as entering does
        // (#19872). Neither adds a history state.
        if multichannel || mask {
            super::keep_view_for_undo_and_redo(s, before, super::RedoView::EnterQuickMask);
        } else if off_mask
            && let Some((from, _)) = before
            && let Some(st) = s.active_mut()
        {
            // Redoing the step targets the Quick Mask again; undoing it leaves the view alone, as before.
            super::keep_step_view(st, from, None, Some(super::RedoView::EnterQuickMask));
        }
    } else {
        // A channel that selects nothing, after entering with a selection, leaves "no pixels
        // selected"; the reply says so for the UI's warning (#17492).
        let before = super::view_before_step(s);
        // Taken before the edit: `fix_view` drops it once Quick Mask is off.
        let (ink, every_ink) = s
            .active_mut()
            .map_or((None, false), |st| (st.channel_view.before_quick_mask.take(), std::mem::take(&mut st.channel_view.all_inks_before_quick_mask)));
        // A Multichannel document's only channel shows again, also when its eye was turned off in
        // Quick Mask (#28415). Set before the edit: with nothing left to show, `fix_view` would
        // bring the hidden colour channels back. Undo and redo keep the eye as they find it (not
        // measured).
        let only_channel_hidden =
            s.active().is_some_and(|st| st.doc.mode == ColorMode::Multichannel && st.doc.channels.len() == 1 && !st.channel_view.alpha_shown(0));
        if only_channel_hidden && let Some(st) = s.active_mut() {
            st.channel_view.set_alpha_visible(0, true);
        }
        let no_pixels = match s.edit("Exit Quick Mask", |doc, _| {
            let Some(q) = doc.quick_mask.take() else { return Ok(false) };
            doc.selection = selection_from(doc, &q);
            Ok(!doc.quick_mask_unselected && doc.selection.is_none() && selects_nothing(&read_plane(&q.surface, doc.bounds())))
        }) {
            Ok(no_pixels) => no_pixels,
            Err(e) => {
                if let Some(st) = s.active_mut() {
                    st.channel_view.before_quick_mask = ink;
                    st.channel_view.all_inks_before_quick_mask = every_ink;
                    if only_channel_hidden {
                        st.channel_view.set_alpha_visible(0, false);
                    }
                }
                return Err(e);
            }
        };
        // A mode change out of Multichannel drops the inks; the stale index would name an
        // unrelated alpha channel (#20747).
        let mut multichannel = false;
        if let Some(st) = s.active_mut() {
            multichannel = st.doc.mode == ColorMode::Multichannel;
            // The only channel shows again whatever was clicked in Quick Mask, so those clicks no
            // longer count as the user's choice for its eye.
            if multichannel && st.doc.channels.len() == 1 {
                st.channel_view.forget_eye_clicks(0);
            }
            if let Some(ink) = ink
                && st.channel_view.target == ChannelTarget::Composite
                && multichannel
                && matches!(ink, ChannelTarget::Alpha(i) if i < st.doc.channels.len())
            {
                st.channel_view.target = ink;
                st.channel_view.all_inks = every_ink;
                super::fix_view(st);
            }
        }
        // Kept for every Multichannel exit, even with no saved ink: a redone entry can save an
        // ink targeted between undo and redo, which the redone exit targets again. An exit that
        // consumed a saved ink keeps its view for undo even when the ink is gone.
        if multichannel || ink.is_some() {
            super::keep_view_for_undo_and_redo(s, before, super::RedoView::ExitQuickMask);
        } else {
            super::keep_inactive_row_for_undo(s, before);
        }
        if no_pixels {
            return Ok(json!({ "quickMask": false, "noPixels": true }));
        }
    }
    // Quick Mask has its own swatch pair (#17490).
    s.sync_tools_quick_mask();
    Ok(json!({ "quickMask": want }))
}

#[cfg(test)]
#[path = "load_selection_no_selection_tests.rs"]
mod load_selection_no_selection_tests;
