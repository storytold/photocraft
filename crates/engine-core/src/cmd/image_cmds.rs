//! Image menu: Image Size, Canvas Size, Crop, Trim, Mode (colour model and
//! bit depth) conversions, Duplicate.

use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;

use photocraft_algo::resample::{
    Resample, crop_surface, largest_resize_rect, resize_image_layer_in_canvas, resize_output_bounds, resize_surface_in_canvas, scaled_rect, translate_surface,
};
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Effect, Effects, Fill, FxPaint, Layer, LayerContent, LayerId, Size, SmartSource};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::before_image_cmds::CanvasStep;
use crate::commands::CommandSpec;
use crate::doc_path::NotFollowed;
use crate::document_preset_cmds::MAX_RESOLUTION;
use crate::link_watch::{MIXED_VERSIONS, Stamp};
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn trim_enabled(s: &Session) -> std::result::Result<(), String> {
    let active = s.active().ok_or("no document open")?;
    if active.doc.mode == ColorMode::Bitmap {
        return Err("not available in Bitmap mode".into());
    }
    Ok(())
}

/// Indexed Color and 8-bit Duotone (#30416) cannot switch to 16 or 32 Bits/Channel.
fn bit_depth_enabled(s: &Session) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or("no document open")?.doc;
    match doc.mode {
        ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
        ColorMode::Duotone if doc.depth == SampleType::U8 => Err("not available in Duotone mode".into()),
        _ => Ok(()),
    }
}

/// 32 Bits/Channel also excludes 8 and 16 bit CMYK and Lab (#25415).
/// A CMYK or Lab document already at 32 bit (not measured) keeps the same-depth no-op.
fn bits32_enabled(s: &Session) -> std::result::Result<(), String> {
    bit_depth_enabled(s)?;
    if let Some(d) = s.active()
        && matches!(d.doc.mode, ColorMode::Cmyk | ColorMode::Lab)
        && d.doc.depth != SampleType::F32
    {
        return Err("not available in CMYK and Lab modes".into());
    }
    Ok(())
}

/// Applies `f` to every pixel surface of a layer tree: content (raster or
/// cached text/shape/smart pixels), fill caches, stored video frames (current and original),
/// a generative layer's variations, and (if `masks`) masks.
pub(crate) fn for_each_surface(layers: &mut [Layer], masks: bool, f: &mut dyn FnMut(&mut Surface, bool)) {
    for l in layers {
        for_each_layer_surface(l, masks, f);
        if let Some(children) = l.children_mut() {
            for_each_surface(children, masks, f);
        }
    }
}

// Visit only this node, so Image Size can choose its noise policy once per layer without
// changing the traversal or sampling policy of existing callers.
fn for_each_layer_surface(l: &mut Layer, masks: bool, f: &mut dyn FnMut(&mut Surface, bool)) {
    if masks && let Some(m) = &mut l.mask {
        f(&mut m.surface, true);
    }
    if let Some(fc) = &mut l.fill_cache {
        f(&mut fc.surface, false);
    }
    // The displayed content is only a copy of the frame at the playhead; the other frames
    // would keep the old geometry and depth and come back stale when scrubbing (#4956).
    if let Some(v) = &mut l.video {
        for frame in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
            f(frame, false);
        }
    }
    // A generative layer's stored variations resize with the pixels it currently shows.
    if let Some(g) = &mut l.generative {
        for v in &mut std::sync::Arc::make_mut(g).variations {
            f(v, false);
        }
    }
    match &mut l.content {
        LayerContent::Raster(s) => f(s, false),
        LayerContent::Text(t) => {
            if let Some(c) = &mut t.cache {
                f(c, false)
            }
        }
        LayerContent::Shape(sh) => {
            if let Some(c) = &mut sh.cache {
                f(c, false)
            }
        }
        LayerContent::Smart(sm) => {
            if let Some(c) = &mut sm.cache {
                f(c, false)
            }
            // Selection-derived smart-filter masks live in document coordinates. Every
            // canvas resize/translation must carry them with the smart object's cache;
            // otherwise toggling a filter recomputes its coverage at stale positions (#3077).
            if masks && let Some(mask) = &mut sm.filter_mask {
                f(&mut mask.surface, true);
            }
        }
        _ => {}
    }
}

// Refresh::All redraws shapes and generated text after resizing. Only imported text
// whose original face is unavailable keeps its mapped pixels. Smart caches are taken
// before traversal and receive noise only in restore_unrendered when fallback is used.
fn keeps_resized_noise_pixels(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Shape(_) => false,
        LayerContent::Text(text) => crate::canvas_geom::keeps_own_pixels(text),
        _ => true,
    }
}

/// Drops every fill cache of a layer tree. A fill layer covers the whole canvas, but its cache
/// (the pixels a PSD stored) only the old one: after the canvas grows the fill must re-render
/// from its model, or the added area stays transparent (#7362).
pub(crate) fn drop_fill_caches(layers: &mut [Layer]) {
    for l in layers {
        l.fill_cache = None;
        if let LayerContent::Group(g) = &mut l.content {
            drop_fill_caches(&mut g.children);
        }
    }
}

/// Converts every pixel surface of a layer tree (masks included) to `depth`.
pub(crate) fn convert_layers_depth(layers: &mut [Layer], depth: SampleType) {
    for_each_surface(layers, true, &mut |surf, _| {
        let f = surf.format().with_sample(depth);
        *surf = surf.convert(f);
    });
}

pub fn for_each_layer(layers: &mut [Layer], f: &mut dyn FnMut(&mut Layer)) {
    for l in layers {
        f(l);
        if let Some(ch) = l.children_mut() {
            for_each_layer(ch, f);
        }
    }
}

/// Scales a layer's feathers by `k` as the pixels scale. Mask feather is drawn in document pixels,
/// so its soft edge scales with them too, within the 0..1000 px the Properties panel allows.
pub(crate) fn scale_feathers(l: &mut Layer, k: f32) {
    let feathers = [l.mask.as_mut().map(|m| &mut m.feather), l.vector_mask.as_mut().map(|m| &mut m.feather)];
    let content = match &mut l.content {
        LayerContent::Shape(sh) => Some(&mut sh.feather),
        LayerContent::Smart(so) => so.filter_mask.as_mut().map(|m| &mut m.feather),
        _ => None,
    };
    for feather in feathers.into_iter().chain([content]).flatten() {
        *feather = (*feather * k).clamp(0.0, 1000.0);
    }
}

/// Forgets the PSD layer-record rects of a layer tree: a change that moves or rescales the pixels
/// other than by a plain shift leaves them in a coordinate system the document no longer uses.
pub(crate) fn clear_psd_rects(layers: &mut [Layer]) {
    for_each_layer(layers, &mut |l| l.psd_rect = None);
    forget_footage_places(layers);
}

/// Forgets how far video layers were moved, so Replace Footage puts footage at the origin again. Where it lands in a
/// document that was cropped, resized or turned after the move was not measured in the reference application (#31784).
fn forget_footage_places(layers: &mut [Layer]) {
    for_each_layer(layers, &mut |l| {
        if let Some(v) = &mut l.video {
            v.moved = (0, 0);
        }
    });
}

/// Assign new layer ids to a copied document and update every saved layer reference.
///
/// A document copy needs fresh identities, but its comps and variable definitions must
/// still target the copied layers. Deliberately leave references to already-deleted
/// layers untouched so their missing-layer warnings remain meaningful. The same applies
/// to Last Document State.
pub(crate) fn reidentify_copied_layers(doc: &mut Document) {
    let mut ids = std::collections::HashMap::new();
    for_each_layer(&mut doc.layers, &mut |layer| {
        let previous = layer.id;
        layer.id = LayerId::fresh();
        ids.insert(previous, layer.id);
    });

    let remap = |comp: &mut photocraft_doc::LayerComp| {
        for state in &mut comp.states {
            if let Some(&new_id) = ids.get(&state.layer) {
                state.layer = new_id;
            }
        }
    };
    for comp in &mut doc.layer_comps {
        remap(comp);
    }
    if let Some(last) = &mut doc.last_document_state {
        remap(last);
    }
    for def in &mut doc.variables.defs {
        if let Some(&new_id) = ids.get(&def.layer) {
            def.layer = new_id;
        }
    }
    for slice in &mut doc.slices.list {
        if let Some(&new_id) = slice.layer.and_then(|layer| ids.get(&layer)) {
            slice.layer = Some(new_id);
        }
    }
}

/// Scale every size and distance of a style by `k` (Image Size's Scale Styles), with pattern scales
/// kept within 1..1000 %. Layer Style › Scale Effects uses [`scale_effects_rounded`] instead.
pub fn scale_effects(fx: &mut Effects, k: f32) {
    scale_effects_with(fx, k, true);
}

/// Layer Style › Scale Effects at `pct` percent (#14989): every size and distance is stored rounded
/// half up to a whole pixel and held to its field's range, as the reference does (Distance 3 /
/// Size 7 at 50 % become 2 / 4). Bevel Soften is rounded but not capped; pattern scales are held
/// to 1..1000 % as in [`scale_effects`]. Computed as `v × pct / 100` in f64, so a whole value at
/// a whole percent lands exactly on its half (10 at 35 % is 3.5, not 3.4999).
/// 100 % is a no-op: nothing is rounded and psd_raw stays.
pub fn scale_effects_rounded(fx: &mut Effects, pct: f64) {
    // 100 % is not a change: nothing is rounded or held to a range, and psd_raw stays.
    if pct == 100.0 {
        return;
    }
    const SIZE: (f64, f64) = (0.0, 250.0);
    const DISTANCE: (f64, f64) = (0.0, 30000.0);
    let px = |v: &mut f32, (min, max): (f64, f64)| *v = whole_px(f64::from(*v) * pct / 100.0, min, max);
    let k = (pct / 100.0) as f32;
    let pattern = |scale: &mut f32| scale_pattern(scale, k, true);
    for e in &mut fx.items {
        match e {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => {
                px(&mut s.distance, DISTANCE);
                px(&mut s.size, SIZE);
            }
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => px(&mut g.size, SIZE),
            Effect::Stroke(s) => {
                px(&mut s.size, (1.0, 250.0));
                if let FxPaint::Pattern { scale, .. } = &mut s.paint {
                    pattern(scale);
                }
            }
            Effect::Satin(s) => {
                px(&mut s.distance, SIZE);
                px(&mut s.size, SIZE);
            }
            Effect::BevelEmboss(b) => {
                px(&mut b.size, SIZE);
                px(&mut b.soften, (0.0, f64::from(f32::MAX)));
                if let Some(t) = &mut b.texture {
                    pattern(&mut t.scale);
                }
            }
            Effect::PatternOverlay { scale, .. } => pattern(scale),
            Effect::GradientOverlay { .. } | Effect::ColorOverlay { .. } => {}
        }
    }
    fx.psd_raw = None;
}

/// `v` rounded half up to a whole number within `min..=max`, as an f32; NaN (a zero value at an
/// infinite scale) is `min`, and an infinite value is held to the range.
fn whole_px(v: f64, min: f64, max: f64) -> f32 {
    if v.is_nan() { min as f32 } else { (v + 0.5).floor().clamp(min, max) as f32 }
}

/// [`scale_effects`] for a preview that draws a style at a reduced resolution: pattern scales
/// follow `k` exactly, so the preview matches the style it stands for (a 2 % pattern drawn at a
/// quarter of the size is 0.5 %, not the dialog's 1 % minimum). Pattern phases are in pixels, so
/// they follow `k` too.
pub fn scale_effects_preview(fx: &mut Effects, k: f32) {
    scale_effects_with(fx, k, false);
    let phase = |p: &mut (f32, f32)| *p = (p.0 * k, p.1 * k);
    for e in &mut fx.items {
        match e {
            Effect::Stroke(s) => phase(&mut s.fill.phase),
            Effect::BevelEmboss(b) => {
                if let Some(t) = &mut b.texture {
                    phase(&mut t.phase);
                }
            }
            Effect::PatternOverlay { phase: p, .. } => phase(p),
            _ => {}
        }
    }
}

fn scale_effects_with(fx: &mut Effects, k: f32, clamp: bool) {
    let pattern = |scale: &mut f32| scale_pattern(scale, k, clamp);
    for e in &mut fx.items {
        match e {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => {
                s.distance *= k;
                s.size *= k;
            }
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => g.size *= k,
            Effect::Stroke(s) => s.size *= k,
            Effect::Satin(s) => {
                s.distance *= k;
                s.size *= k;
            }
            Effect::BevelEmboss(b) => {
                b.size *= k;
                b.soften *= k;
                if let Some(t) = &mut b.texture {
                    pattern(&mut t.scale);
                }
            }
            Effect::PatternOverlay { scale, .. } => pattern(scale),
            Effect::GradientOverlay { .. } | Effect::ColorOverlay { .. } => {}
        }
        if let Effect::Stroke(s) = e
            && let FxPaint::Pattern { scale, .. } = &mut s.paint
        {
            pattern(scale);
        }
    }
    // Effects changed: the preserved PSD block no longer applies.
    if k != 1.0 {
        fx.psd_raw = None;
    }
}

/// Scale a style's pattern scale; with `clamp`, kept within the 1..1000 % the Layer Style dialog
/// and the reference application allow (a 10 % pattern reduced to 5 % stays at 1 %).
fn scale_pattern(scale: &mut f32, k: f32, clamp: bool) {
    let (min, max) = photocraft_doc::effects::PATTERN_SCALE_RANGE;
    let v = *scale * k;
    if !v.is_nan() {
        *scale = if clamp { v.clamp(min, max) } else { v };
    }
}

/// Scale the tile period (within the pattern scale range) and move the pixel-space phase of a
/// pattern `fill`. Returns the unclamped scaled period, or `None` for other fills.
fn scale_pattern_fill(fill: &mut Fill, sx: f64, sy: f64, k: f32) -> Option<f32> {
    let Fill::Pattern { scale, phase, .. } = fill else { return None };
    let resized_scale = *scale * k;
    scale_pattern(scale, k, true);
    *phase = ((f64::from(phase.0) * sx) as f32, (f64::from(phase.1) * sy) as f32);
    Some(resized_scale)
}

/// A Pattern Fill is document content. Scale its editable tile period even when Scale Styles
/// is off, and move the pixel-space phase with the image. Keep a matching imported cache when
/// the new scalar pattern scale describes the resized pixels; otherwise draw from the model.
fn resize_pattern_fill(layer: &mut Layer, sx: f64, sy: f64, k: f32, proportional: bool) {
    // Shape fills and strokes are redrawn from their vector data after the resize.
    if let LayerContent::Shape(sh) = &mut layer.content {
        if let Some(fill) = &mut sh.fill {
            scale_pattern_fill(fill, sx, sy, k);
        }
        if let Some(stroke) = &mut sh.stroke {
            scale_pattern_fill(&mut stroke.paint, sx, sy, k);
        }
        return;
    }
    let LayerContent::Fill(fill) = &mut layer.content else { return };
    let cache_matches = layer.fill_cache.as_ref().is_some_and(|cache| cache.fill == *fill);
    let Some(resized_scale) = scale_pattern_fill(fill, sx, sy, k) else { return };
    let Fill::Pattern { scale, .. } = fill else { return };
    if proportional && *scale == resized_scale && cache_matches {
        if let Some(cache) = &mut layer.fill_cache {
            cache.fill = fill.clone();
        }
    } else {
        layer.fill_cache = None;
    }
}

/// Image Size's resampling methods; `None` changes the resolution only.
#[derive(Clone, Copy)]
enum Method {
    None,
    Filter(Resample),
    /// Photoshop's Automatic: Preserve Details where the image grows, Bicubic Sharper otherwise.
    Automatic,
}

fn parse_resample(s: &str) -> Method {
    Method::Filter(match s {
        "none" => return Method::None,
        "automatic" => return Method::Automatic,
        "nearest" | "nearestNeighbor" => Resample::Nearest,
        "bilinear" => Resample::Bilinear,
        "bicubicSmoother" => Resample::BicubicSmoother,
        "bicubicSharper" => Resample::BicubicSharper,
        "bicubicAutomatic" => Resample::BicubicAutomatic,
        "lanczos" => Resample::Lanczos,
        "preserveDetails" => Resample::PreserveDetails,
        _ => Resample::Bicubic,
    })
}

/// The largest raster Image Size resamples to: the decoders' default allocation budget.
pub(crate) const MAX_RESAMPLE_BYTES: u64 = if cfg!(target_pointer_width = "64") { 8 << 30 } else { 2 << 30 };

/// Keep pixel defaults while rejecting an explicit unsupported dimension unit.
fn size_units<'a>(p: &'a Value, cmd: &str, allowed: &[&str]) -> Result<&'a str> {
    let Some(value) = p.get("units") else { return Ok("px") };
    let units = value.as_str().filter(|unit| allowed.contains(unit)).ok_or_else(|| bad(cmd, "unsupported `units` for these dimensions"))?;
    Ok(units)
}

/// Resolve a positive dimension before rounding, rejecting invalid or overflowing conversions.
fn scaled_dimension(p: &Value, key: &str, scale: f64, cmd: &str) -> Result<Option<f64>> {
    let Some(value) = p.get(key).filter(|value| !value.is_null()) else { return Ok(None) };
    let value = value.as_f64().filter(|value| value.is_finite() && *value > 0.0).ok_or_else(|| bad(cmd, format!("`{key}` must be a positive number")))? * scale;
    if !value.is_finite() || value <= 0.0 {
        return Err(bad(cmd, format!("`{key}` cannot be converted to pixels")));
    }
    Ok(Some(value))
}

/// Image → Image Size.
fn image_size(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let noise = match p.get("noise") {
        None => 0,
        Some(value) => value.as_u64().filter(|&amount| amount <= 100).ok_or_else(|| bad("image.imageSize", "`noise` must be an integer from 0 to 100"))? as u8,
    };
    let (ow, oh) = (d.doc.size.width, d.doc.size.height);
    let resample = parse_resample(p.get("resample").and_then(Value::as_str).unwrap_or("bicubic"));
    // An Indexed Color document holds only its colour table's colours, and a save quantises to
    // them: interpolation showed blends that the saved file didn't have (#6019). A Bitmap
    // document likewise holds only black and white (#14791).
    let resample = match resample {
        Method::Filter(_) | Method::Automatic if matches!(d.doc.mode, ColorMode::Indexed | ColorMode::Bitmap) => Method::Filter(Resample::Nearest),
        m => m,
    };
    let mut pw = p.get("width").and_then(Value::as_f64);
    let mut ph = p.get("height").and_then(Value::as_f64);
    if size_units(p, "image.imageSize", &["px", "pt"])? == "pt" && !matches!(resample, Method::None) {
        // Recorded points are 1/72 inch, resolved against this document at playback.
        let scale = f64::from(d.doc.resolution_dpi) / 72.0;
        pw = scaled_dimension(p, "width", scale, "image.imageSize")?;
        ph = scaled_dimension(p, "height", scale, "image.imageSize")?;
    }
    // `percent` scales both sides (what a Photoshop action records as "200%"); an explicit side wins.
    // A null `percent` is omitted, like a null side or resolution.
    if let Some(pc) = p.get("percent").filter(|value| !value.is_null()) {
        let pc = pc.as_f64().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| bad("image.imageSize", "`percent` must be a positive number"))?;
        pw = pw.or(Some(ow as f64 * pc / 100.0));
        ph = ph.or(Some(oh as f64 * pc / 100.0));
    }
    // The document range File › New and the dialog's field allow; outside it, refuse rather than
    // clamp (#9260: 1e39 became inf as f32, then silently 10000 ppi). The document's own
    // resolution always passes: an imported file may have one outside the range, and the dialog
    // sends it back unchanged (exactly: a value that only rounds to it as f32 is refused).
    let own_dpi = f64::from(d.doc.resolution_dpi);
    let dpi = match p.get("resolution") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let r = v.as_f64().filter(|&r| r.is_finite() && ((1.0..=MAX_RESOLUTION).contains(&r) || r == own_dpi));
            Some(r.ok_or_else(|| bad("image.imageSize", format!("`resolution` = {v} must be a number of pixels per inch from 1 to {MAX_RESOLUTION}")))?)
        }
    };
    // `keepPrintSize`: only the resolution given, the pixels follow it (Photoshop's Image Size
    // with Resample on, as an action records it). An unchanged resolution keeps the pixels.
    if p.get("keepPrintSize").and_then(Value::as_bool) == Some(true)
        && pw.is_none()
        && ph.is_none()
        && let Some(r) = dpi
        && r != own_dpi
    {
        let old = own_dpi.max(1.0);
        pw = Some(ow as f64 * r / old);
        ph = Some(oh as f64 * r / old);
    }
    // Missing dimension keeps the aspect ratio.
    let (nw, nh) = match (pw, ph) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * oh as f64 / ow.max(1) as f64),
        (None, Some(h)) => (h * ow as f64 / oh.max(1) as f64, h),
        (None, None) => (ow as f64, oh as f64),
    };
    let (nw, nh) = (nw.round().clamp(1.0, 300_000.0) as u32, nh.round().clamp(1.0, 300_000.0) as u32);
    // Each side may reach 300000 px, but resampling writes real pixels: refuse a canvas whose
    // raster alone would pass the budget, before allocating any of it (#1544).
    if !matches!(resample, Method::None) && (nw, nh) != (ow, oh) {
        check_resample_budget("image.imageSize", &d.doc, nw, nh, ", or turn Resample off to change only the resolution")?;
    }
    let scale_styles = p.get("scaleStyles").and_then(Value::as_bool).unwrap_or(true);
    // Only the explicit Preserve Details enlargement exposes this control. Zero and
    // inactive authored values use exactly the existing resampling path.
    let noise = if noise > 0 && matches!(resample, Method::Filter(Resample::PreserveDetails)) && (nw > ow || nh > oh) {
        Some((noise, image_size_noise_peak(&d.doc, nw, nh)?))
    } else {
        None
    };
    if !matches!(resample, Method::None) && (nw, nh) != (ow, oh) {
        // Before the sampler map or the document change: a resize that doesn't fit would trap on the web (#10024).
        let need = crate::memory_gate::image_size_need(&d.doc, nw, nh);
        // An unknown embedded-source estimate deliberately uses MAX: native admission
        // permits its cached fallback, while wasm refuses it. Preserve that sentinel;
        // overflow of an otherwise finite estimate must still refuse before mutation.
        let need = if need == u64::MAX {
            need
        } else {
            need.checked_add(noise.as_ref().map_or(0, |(_, peak)| peak.forecast_extra))
                .ok_or_else(|| bad("image.imageSize", "the resize workspace is too large"))?
        };
        crate::memory_gate::ensure(&format!("resize the image to {nw} x {nh} px"), need)?;
        // Color Sampler points scale with the pixels (same map `transform_geometry` applies).
        let (sx, sy) = (f64::from(nw) / f64::from(ow.max(1)), f64::from(nh) / f64::from(oh.max(1)));
        s.set_sampler_map(photocraft_geom::Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] });
    }
    let filter = match resample {
        Method::None => None,
        Method::Filter(f) => Some(f),
        Method::Automatic if nw > ow || nh > oh => Some(Resample::PreserveDetails),
        Method::Automatic => Some(Resample::BicubicSharper),
    };
    s.set_canvas_step(CanvasStep::Resize {
        cmd: "image.imageSize",
        resolution: dpi.map(|r| r as f32),
        resample: filter.map(|f| (Size::new(nw, nh), f)),
        scale_styles,
        noise: noise.as_ref().map(|(amount, _)| *amount),
    });
    let noise = noise.map(|(amount, peak)| (amount, peak.worker_bytes));
    let edit = move |doc: &mut Document, _: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
        // Image Size clears the active Ruler Tool line for both resampled and resolution-only
        // changes, while keeping the measurement scale and logged rows (#16545).
        doc.measurement.ruler = None;
        if let Some(r) = dpi {
            // Type keeps its pixel size; resampling below then scales it with the pixels.
            crate::canvas_geom::set_resolution(doc, r as f32);
        }
        let Some(filter) = filter else { return Ok(doc.size) };
        // Resampling to a new pixel size drops the selection rather than scaling it, as Photoshop
        // does (#13856); undo brings it back with the old size. Taken before the resample so it
        // isn't scaled for nothing. A resolution-only change (returned above) keeps it.
        if (nw, nh) != (ow, oh) {
            doc.selection = None;
        }
        crate::canvas_geom::keeping_count_points(doc, |doc| resample_doc_with_noise(doc, "image.imageSize", nw, nh, filter, scale_styles, noise))?;
        Ok(doc.size)
    };
    // The size the document has now: without resampling `width`/`height` are ignored (#1815).
    crate::jobs::edit_job(s, "Image Size", edit, |size| json!({ "width": size.width, "height": size.height }))
}

/// Refuses to resample `doc` to `nw` x `nh` px when the raster alone would pass the budget, before
/// allocating any of it (#1544). `hint` ends the message with what the caller can do instead.
pub(crate) fn check_resample_budget(cmd: &str, doc: &Document, nw: u32, nh: u32, hint: &str) -> Result<()> {
    let bpp = doc.pixel_format().bytes_per_pixel().max(1) as u64;
    let bytes = u64::from(nw).saturating_mul(u64::from(nh)).saturating_mul(bpp);
    if bytes <= MAX_RESAMPLE_BYTES {
        return Ok(());
    }
    let mp = u64::from(nw).saturating_mul(u64::from(nh)) / 1_000_000;
    let max_mp = MAX_RESAMPLE_BYTES / bpp / 1_000_000;
    Err(bad(cmd, format!("{nw} x {nh} px is {mp} megapixels; resampling at this bit depth is limited to {max_mp} megapixels. Choose a smaller size{hint}")))
}

/// Like [`check_resample_budget`] for a command that, besides resampling the document to
/// `nw` x `nh` px, holds `work_bytes_per_px` more bytes per pixel of full-canvas working buffers
/// (a composite, a mask, an output layer) at once.
pub(crate) fn check_working_budget(cmd: &str, doc: &Document, nw: u32, nh: u32, work_bytes_per_px: u64, hint: &str) -> Result<()> {
    let bpp = (doc.pixel_format().bytes_per_pixel().max(1) as u64).saturating_add(work_bytes_per_px);
    let px = u64::from(nw).saturating_mul(u64::from(nh));
    if px.saturating_mul(bpp) <= MAX_RESAMPLE_BYTES {
        return Ok(());
    }
    let max_mp = MAX_RESAMPLE_BYTES / bpp / 1_000_000;
    Err(bad(cmd, format!("{nw} x {nh} px is {} megapixels; this conversion is limited to {max_mp} megapixels. Choose a smaller size{hint}", px / 1_000_000)))
}

/// Resamples the whole document (pixels, masks, channels, selection, effects, vectors, guides) to
/// `nw` x `nh` px with `filter`: the body of Image Size, shared by the Crop tool's W x H x Resolution
/// mode. Callers check [`check_resample_budget`] for the new canvas first; the pixels outside the
/// canvas are scaled too, so a surface they would grow past the budget is refused here (#9212).
pub(crate) fn resample_doc(doc: &mut Document, cmd: &str, nw: u32, nh: u32, filter: Resample) -> Result<()> {
    resample_doc_with_styles(doc, cmd, nw, nh, filter, true)
}

/// Resize document content while optionally retaining layer-effect sizes in pixels.
fn resample_doc_with_styles(doc: &mut Document, cmd: &str, nw: u32, nh: u32, filter: Resample, scale_styles: bool) -> Result<()> {
    resample_doc_with_noise(doc, cmd, nw, nh, filter, scale_styles, None)
}

/// Image Size's positive-noise route; shared Crop and other resizing callers keep None.
pub(crate) fn resample_doc_with_noise(
    doc: &mut Document,
    cmd: &str,
    nw: u32,
    nh: u32,
    filter: Resample,
    scale_styles: bool,
    noise: Option<(u8, usize)>,
) -> Result<()> {
    let (ow, oh) = (doc.size.width, doc.size.height);
    let (sx, sy) = (nw as f64 / ow.max(1) as f64, nh as f64 / oh.max(1) as f64);
    if (sx - 1.0).abs() < 1e-12 && (sy - 1.0).abs() < 1e-12 {
        return Ok(());
    }
    check_hidden_resample_budget(cmd, doc, sx, sy, filter)?;
    forget_footage_places(&mut doc.layers);
    // Content that reaches the canvas edge keeps it: a Background stays opaque to the border.
    let canvas = Rect::from_xywh(0, 0, ow, oh);
    let taken = crate::smart_cmds::take_caches(&mut doc.layers);
    if noise.is_some() {
        let mut failure = None;
        for_each_layer(&mut doc.layers, &mut |layer| {
            let content_noise = keeps_resized_noise_pixels(layer);
            let content = layer.surface().map(std::ptr::from_ref);
            for_each_layer_surface(layer, true, &mut |surf, is_mask| {
                if failure.is_some() {
                    return;
                }
                // Masks keep Bilinear without smoothing, and this layer's generated content cache is
                // skipped because Refresh::All replaces it. Fill caches, video frames and variations are
                // smoothed, as `image_size_noise_peak` forecasts.
                let noise = if is_mask || (!content_noise && content == Some(std::ptr::from_ref(surf))) { None } else { noise };
                match resize_image_surface(surf, sx, sy, if is_mask { Resample::Bilinear } else { filter }, canvas, noise) {
                    Ok(resized) => *surf = resized,
                    Err(error) => failure = Some(error),
                }
            });
        });
        if let Some(error) = failure {
            return Err(error);
        }
    } else {
        for_each_surface(&mut doc.layers, true, &mut |surf, is_mask| {
            *surf = if cmd == "image.imageSize" && !is_mask {
                resize_image_layer_in_canvas(surf, sx, sy, filter, canvas)
            } else {
                resize_surface_in_canvas(surf, sx, sy, if is_mask { Resample::Bilinear } else { filter }, canvas)
            };
        });
    }
    let k = ((sx + sy) / 2.0) as f32;
    // Each side rounds by up to half a pixel, so the factors may differ by that much per side.
    let proportional = (sx - sy).abs() <= 0.5 / f64::from(ow.max(1)) + 0.5 / f64::from(oh.max(1));
    for_each_layer(&mut doc.layers, &mut |l| {
        l.psd_rect = None;
        resize_pattern_fill(l, sx, sy, k, proportional);
        crate::smart_cmds::mockup::scale_calibration(l, canvas, sx, sy);
        if scale_styles {
            scale_effects(&mut l.effects, k);
        }
        // Canvas resampling scales the whole appearance, including shape strokes (#8341).
        // Dash lengths and offsets are already expressed in multiples of this width.
        if let LayerContent::Shape(sh) = &mut l.content
            && let Some(stroke) = &mut sh.stroke
        {
            stroke.width *= k;
        }
        scale_feathers(l, k);
    });
    for ch in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        ch.surface = resize_surface_in_canvas(&ch.surface, sx, sy, Resample::Bilinear, canvas);
    }
    if let Some(sel) = &doc.selection {
        doc.selection = Some(resize_surface_in_canvas(sel, sx, sy, Resample::Bilinear, canvas));
    }
    // Vector geometry, guides and marks scale with the pixels; vectors re-render sharp.
    crate::canvas_geom::transform_geometry(doc, &photocraft_geom::Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] });
    doc.size = Size::new(nw, nh);
    crate::canvas_geom::refresh_before_mockups(doc);
    if noise.is_some() {
        crate::smart_cmds::restore_unrendered(doc, taken, |c, _| resize_image_surface(c, sx, sy, filter, canvas, noise))?;
    } else {
        let Ok(()) = crate::smart_cmds::restore_unrendered(doc, taken, |c, _| Ok::<_, Infallible>(resize_surface_in_canvas(c, sx, sy, filter, canvas)));
    }
    for id in crate::layer_multi_cmds::affected_mockups(doc, &[], true) {
        crate::smart_cmds::refresh(doc, id)?;
    }
    Ok(())
}

fn resize_noise_error(error: photocraft_algo::resize_noise::Error) -> EngineError {
    use photocraft_algo::resize_noise::Error;
    match error {
        Error::Allocation(error) => error.into(),
        Error::Cancelled => EngineError::Cancelled,
        Error::InvalidAmount | Error::BudgetExceeded { .. } => bad("image.imageSize", error.to_string()),
    }
}

fn resize_image_surface(source: &Surface, sx: f64, sy: f64, filter: Resample, canvas: Rect, noise: Option<(u8, usize)>) -> Result<Surface> {
    let resized = resize_surface_in_canvas(source, sx, sy, filter, canvas);
    match noise {
        Some((amount, budget)) => {
            let area = scaled_rect(source.content_bounds().union(&canvas), sx, sy);
            photocraft_algo::resize_noise::reduce_noise(resized, area, amount, budget, &photocraft_raster::Interrupt::NONE).map_err(resize_noise_error)
        }
        None => Ok(resized),
    }
}

// Bound the actual resampler's stored support, not the empty span between it and
// the canvas. The sparse worker plans neighbours of complete stored tiles, so align
// before adding its one-pixel halo and clipping to the unchanged smoothing domain.
fn noise_surface_tiles(surface: &Surface, sx: f64, sy: f64, canvas: Rect) -> Result<(usize, usize)> {
    let support = resize_output_bounds(surface, sx, sy, Resample::PreserveDetails);
    if support.is_empty() {
        return Ok((0, 0));
    }
    let first = photocraft_geom::TileCoord::containing(support.x0, support.y0).rect();
    let last = photocraft_geom::TileCoord::containing(support.x1.saturating_sub(1), support.y1.saturating_sub(1)).rect();
    let domain = scaled_rect(surface.content_bounds().union(&canvas), sx, sy);
    let candidates = first.union(&last).inflate(1).intersect(&domain);
    let count = |rect: Rect| usize::try_from(rect.tile_count()).map_err(|_| bad("image.imageSize", "the noise workspace is too large"));
    Ok((count(support)?, count(candidates)?))
}

#[derive(Default)]
struct NoisePeak {
    worker_bytes: usize,
    forecast_extra: u64,
}

/// What Image Size's noise reduction needs to resample `doc` to `size`: the bytes its worker may use, and what it adds
/// to the memory estimate of the resize.
pub(crate) fn noise_need(doc: &Document, size: Size) -> Result<(usize, u64)> {
    image_size_noise_peak(doc, size.width, size.height).map(|peak| (peak.worker_bytes, peak.forecast_extra))
}

/// Forecast the largest extra cost of the one surface being smoothed over the
/// existing resize estimate. This is not a bound on the whole operation: it does
/// not revise the baseline for previously finalized surfaces or reserve native memory.
fn image_size_noise_peak(doc: &Document, nw: u32, nh: u32) -> Result<NoisePeak> {
    let sx = f64::from(nw) / f64::from(doc.size.width.max(1));
    let sy = f64::from(nh) / f64::from(doc.size.height.max(1));
    let surface_credit = crate::memory_gate::image_size_surface_need(doc, nw, nh);
    let mut peak = NoisePeak::default();
    let mut visit = |surface: &Surface, baseline_credit: u64| -> Result<()> {
        if surface.tile_count() == 0 {
            return Ok(());
        }
        let (source_tiles, output_tiles) = noise_surface_tiles(surface, sx, sy, doc.bounds())?;
        if source_tiles == 0 {
            return Ok(());
        }
        let bytes = photocraft_algo::resize_noise::workspace_bytes(source_tiles, output_tiles, surface.format())
            .map_err(|error| bad("image.imageSize", error.to_string()))?;
        if bytes as u64 > MAX_RESAMPLE_BYTES {
            return Err(bad("image.imageSize", "the noise workspace is too large; choose a smaller size"));
        }
        let source_bytes = photocraft_raster::stored_tiles_bytes(source_tiles as u64, &surface.format());
        if source_bytes == u64::MAX {
            return Err(bad("image.imageSize", "the noise workspace is too large"));
        }
        let packed =
            photocraft_algo::resize_noise::packed_reload_bytes(source_tiles, surface.format()).map_err(|error| bad("image.imageSize", error.to_string()))?;
        let extra = (bytes as u64)
            .checked_add(source_bytes.saturating_sub(baseline_credit))
            .and_then(|need| need.checked_add(packed))
            .ok_or_else(|| bad("image.imageSize", "the noise workspace is too large"))?;
        peak.worker_bytes = peak.worker_bytes.max(bytes);
        peak.forecast_extra = peak.forecast_extra.max(extra);
        Ok(())
    };
    for (_, _, layer) in doc.walk() {
        if keeps_resized_noise_pixels(layer)
            && let Some(surface) = layer.surface()
        {
            let credit = surface_credit(surface.tile_count(), false);
            visit(surface, credit)?;
        }
        for variation in layer.generative.iter().flat_map(|g| &g.variations) {
            visit(variation, surface_credit(variation.tile_count(), true))?;
        }
        // The baseline estimates layer.surface() and masks, not these separate caches.
        if let Some(cache) = &layer.fill_cache {
            visit(&cache.surface, 0)?;
        }
        if let Some(video) = &layer.video {
            for surface in video.frames.iter().chain(video.original_frames.iter().flatten()) {
                visit(surface, 0)?;
            }
        }
    }
    Ok(peak)
}

/// [`check_resample_budget`] for the largest surface [`resample_doc`] stores while scaling by
/// `sx` x `sy` with `filter` (masks, channels and the selection with Bilinear): each keeps its
/// pixels outside the canvas (a crop that didn't delete them, a layer moved off the canvas), and
/// those grow with the scale like the rest. A bicubic shrink also stores the image between its
/// two passes, one axis still at its old size ([`largest_resize_rect`]). The refusal suggests
/// Delete Cropped Pixels only when the surfaces over the budget are all ones it clips
/// ([`delete_cropped_pixels`]).
pub(crate) fn check_hidden_resample_budget(cmd: &str, doc: &mut Document, sx: f64, sy: f64, filter: Resample) -> Result<()> {
    let new_canvas = scaled_rect(doc.bounds(), sx, sy);
    // The surfaces Delete Cropped Pixels clips; masks, channels, the selection, type, shapes and
    // smart objects keep their pixels outside the crop.
    let mut clipped: HashSet<*const Surface> = HashSet::new();
    for_each_layer(&mut doc.layers, &mut |l| {
        clipped.extend(l.fill_cache.as_ref().map(|fc| std::ptr::from_ref(&fc.surface)));
        if let Some(v) = &l.video {
            clipped.extend(v.frames.iter().chain(v.original_frames.iter().flatten()).map(std::ptr::from_ref));
        }
        // Detached here, as `for_each_surface` detaches them below, so the addresses recorded
        // are the ones visited there (#17243).
        if let Some(g) = &mut l.generative {
            clipped.extend(std::sync::Arc::make_mut(g).variations.iter().map(std::ptr::from_ref));
        }
        if let LayerContent::Raster(s) = &l.content {
            clipped.insert(std::ptr::from_ref(s));
        }
    });
    let bytes = |(w, h, bpp): (u32, u32, u64)| u64::from(w).saturating_mul(u64::from(h)).saturating_mul(bpp);
    // The largest surface by bytes, and the largest one Delete Cropped Pixels doesn't clip: its
    // width, height and bytes per pixel (a mask has one channel, the layers the document's).
    let (mut largest, mut largest_kept) = ((0u32, 0u32, 1u64), (0u32, 0u32, 1u64));
    let mut visit = |surf: &Surface, filter: Resample| {
        let r = largest_resize_rect(surf.content_bounds(), sx, sy, filter);
        // What stays within the new canvas is already budgeted.
        if r.is_empty() || new_canvas.union(&r) == new_canvas {
            return;
        }
        let this = (r.width(), r.height(), surf.format().bytes_per_pixel().max(1) as u64);
        if bytes(this) > bytes(largest) {
            largest = this;
        }
        if !clipped.contains(&std::ptr::from_ref(surf)) && bytes(this) > bytes(largest_kept) {
            largest_kept = this;
        }
    };
    // The surfaces `resample_doc` scales, smart object caches included.
    for_each_surface(&mut doc.layers, true, &mut |surf, is_mask| visit(surf, if is_mask { Resample::Bilinear } else { filter }));
    for ch in doc.channels.iter().chain(doc.quick_mask.as_ref()) {
        visit(&ch.surface, Resample::Bilinear);
    }
    if let Some(sel) = &doc.selection {
        visit(sel, Resample::Bilinear);
    }
    let (kept, (w, h, bpp)) = if bytes(largest_kept) > MAX_RESAMPLE_BYTES {
        (true, largest_kept)
    } else if bytes(largest) > MAX_RESAMPLE_BYTES {
        (false, largest)
    } else {
        return Ok(());
    };
    let hint = if kept {
        "choose a smaller size (layer masks, channels, the quick mask, the selection, type, shapes and smart objects keep theirs through Crop with Delete Cropped Pixels)"
    } else {
        "choose a smaller size, or delete them first (Crop with Delete Cropped Pixels)"
    };
    let max_mp = MAX_RESAMPLE_BYTES / bpp / 1_000_000;
    Err(bad(
        cmd,
        format!(
            "{w} x {h} px is {} megapixels; resampling at this bit depth is limited to {max_mp} megapixels. The pixels outside the canvas are resampled too: {hint}",
            u64::from(w).saturating_mul(u64::from(h)) / 1_000_000
        ),
    ))
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The flattened document, or an error when the canvas is over the compositor's render cap
/// ([`photocraft_compose::MAX_RENDER_PIXELS`]; `flatten` returns an empty buffer then).
pub(crate) fn flatten_whole(doc: &Document, cmd: &str) -> Result<photocraft_compose::Buffer> {
    let (w, h) = (doc.size.width, doc.size.height);
    let count = u64::from(w) * u64::from(h);
    let operation = if cmd == "image.duplicate" { "duplicate merged" } else { "flatten" };
    let too_large =
        || bad(cmd, format!("the document ({w} x {h} px) is too large to {operation} (flatten limit {} pixels)", photocraft_compose::MAX_RENDER_PIXELS));
    if count > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(too_large());
    }
    let buf = photocraft_compose::flatten(doc);
    if buf.px.len() as u64 != count {
        return Err(too_large());
    }
    Ok(buf)
}

/// Moves every surface, channel, selection and guide by `(dx, dy)`.
///
/// Fails, before moving anything, when some pixels would land outside the i32 coordinate
/// range: the surface copy saturates its target rectangle there, which no longer matches
/// the pixel data and panics (#959).
pub fn translate_doc(doc: &mut Document, cmd: &str, dx: i32, dy: i32) -> Result<()> {
    if dx == 0 && dy == 0 {
        return Ok(());
    }
    let fits = |r: Rect| {
        r.is_empty() || (r.x0.checked_add(dx).is_some() && r.x1.checked_add(dx).is_some() && r.y0.checked_add(dy).is_some() && r.y1.checked_add(dy).is_some())
    };
    let mut ok = true;
    for_each_surface(&mut doc.layers, true, &mut |surf, _| ok = ok && fits(surf.content_bounds()));
    ok = ok
        && doc.channels.iter().chain(doc.quick_mask.as_ref()).all(|ch| fits(ch.surface.content_bounds()))
        && doc.selection.as_ref().is_none_or(|sel| fits(sel.content_bounds()));
    if !ok {
        return Err(bad(cmd, format!("moving the document by ({dx}, {dy}) would push its pixels outside the 32-bit coordinate range")));
    }
    for_each_surface(&mut doc.layers, true, &mut |surf, _| *surf = translate_surface(surf, dx, dy));
    // The stored PSD rects and mockup calibration move with their document coordinates.
    let canvas = doc.bounds();
    for_each_layer(&mut doc.layers, &mut |l| {
        l.psd_rect = l.psd_rect.map(|r| r.translate(dx, dy));
        if let Some(v) = &mut l.video {
            v.moved = (v.moved.0.saturating_add(dx), v.moved.1.saturating_add(dy));
        }
        crate::smart_cmds::mockup::offset_calibration(l, canvas, dx, dy);
    });
    for ch in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        ch.surface = translate_surface(&ch.surface, dx, dy);
    }
    if let Some(sel) = &doc.selection {
        doc.selection = Some(translate_surface(sel, dx, dy));
    }
    // Type, shapes, smart objects, vector masks, paths, guides, slices, notes… (caches above
    // are already translated exactly, so nothing needs re-rendering for the move itself).
    crate::canvas_geom::transform_geometry(doc, &photocraft_geom::Affine::translate(f64::from(dx), f64::from(dy)));
    Ok(())
}

/// A crop or a new canvas size that moves the canvas corner by (`dx`, `dy`) starts the artboards' positions at the new one
/// (#31362).
fn artboards_count_from_the_corner(doc: &mut Document, by: (i32, i32)) {
    if by != (0, 0) {
        doc.artboard_origin = [0, 0];
    }
}

/// Delete Cropped Pixels on a layer tree: crops pixel-layer data only to `r`. Type and smart
/// objects move by shifting their rendered pixels, so cutting those would clip them at the old
/// edge. A video layer's stored frames are its pixels too: the displayed content is only the frame
/// at the playhead, so the others would bring the cropped pixels back when scrubbing (#4956).
fn delete_cropped_pixels(layers: &mut [Layer], r: Rect) {
    for_each_layer(layers, &mut |l| {
        if let Some(fc) = &mut l.fill_cache {
            fc.surface = crop_surface(&fc.surface, r);
        }
        if let Some(v) = &mut l.video {
            for frame in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
                *frame = crop_surface(frame, r);
            }
        }
        // A generative layer's variations are its pixels too (#17243).
        if let Some(g) = &mut l.generative {
            for v in &mut std::sync::Arc::make_mut(g).variations {
                *v = crop_surface(v, r);
            }
        }
        if let LayerContent::Raster(s) = &mut l.content {
            *s = crop_surface(s, r);
        }
    });
}

/// Keeps only the pixels in `keep`, before a turned crop's turn. Type and smart objects stay whole, as in the crop itself:
/// the rotation re-renders them, but a smart object whose source is unavailable keeps its cache.
pub(crate) fn keep_area(doc: &mut Document, keep: Rect) {
    delete_cropped_pixels(&mut doc.layers, keep);
    for_each_layer(&mut doc.layers, &mut |l| {
        if let Some(m) = &mut l.mask {
            m.surface = crop_surface(&m.surface, keep);
        }
    });
    for ch in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        ch.surface = crop_surface(&ch.surface, keep);
    }
}

/// The document's only artboard, when it covers exactly the canvas. The Crop tool frames that
/// board, so its straight crop fits the board to the new canvas, as the reference application's
/// Crop tool resizes the artboard to the frame. Several boards, or one that covers only part of
/// the canvas, keep their own layout.
fn canvas_artboard(doc: &Document) -> Option<LayerId> {
    match doc.artboards().as_slice() {
        [(id, _, board)] if board.rect == doc.bounds() => Some(*id),
        _ => None,
    }
}

/// Fits the board [`canvas_artboard`] found before the crop to the new canvas. A new size drops
/// the size preset it was made from, which no longer describes it; a frame of the board's own size
/// keeps it, as Artboard Options does.
fn fit_canvas_artboard(doc: &mut Document, id: Option<LayerId>) {
    let bounds = doc.bounds();
    if let Some(board) = id.and_then(|id| doc.layer_mut(id)).and_then(|l| l.artboard_mut()) {
        if board.rect.width() != bounds.width() || board.rect.height() != bounds.height() {
            board.preset.clear();
        }
        board.rect = bounds;
    }
}

/// Crops the document to `r` (in current document coordinates).
/// A frame that extends past the canvas fills the Background's new area with `extension` (the
/// background colour, as Photoshop's Crop tool does); other layers get transparent pixels there.
/// Count points keep their document coordinates (#33353).
pub(crate) fn crop_doc(doc: &mut Document, cmd: &str, r: Rect, delete_pixels: bool, extension: [f32; 4]) -> Result<()> {
    crate::canvas_geom::keeping_count_points(doc, |doc| crop_doc_with_shape_paint(doc, cmd, r, delete_pixels, extension, false))
}

/// Trim a layer export's transparent border without repainting its existing shape caches.
pub(crate) fn trim_export_copy(doc: &mut Document, cmd: &str, bounds: Rect) -> Result<()> {
    crop_doc_with_shape_paint(doc, cmd, bounds, true, [0.0; 4], true)
}

fn crop_doc_with_shape_paint(doc: &mut Document, cmd: &str, r: Rect, delete_pixels: bool, extension: [f32; 4], keep_shape_paint: bool) -> Result<()> {
    // The origin moves to (0, 0); `-i32::MIN` has no i32 value (#959).
    let (Some(dx), Some(dy)) = (r.x0.checked_neg(), r.y0.checked_neg()) else {
        return Err(bad(cmd, format!("the crop origin ({}, {}) can't be moved to (0, 0) within the 32-bit coordinate range", r.x0, r.y0)));
    };
    let old_canvas = doc.bounds();
    let extends = r.x0 < old_canvas.x0 || r.y0 < old_canvas.y0 || r.x1 > old_canvas.x1 || r.y1 > old_canvas.y1;
    if delete_pixels {
        delete_cropped_pixels(&mut doc.layers, r);
    }
    translate_doc(doc, cmd, dx, dy)?;
    // A Trim that finds nothing to cut also comes here, and moves nothing.
    if r != old_canvas {
        forget_footage_places(&mut doc.layers);
    }
    artboards_count_from_the_corner(doc, (dx, dy));
    doc.size = Size::new(r.width(), r.height());
    // A Background cannot hold transparent pixels: like an opaque Canvas Size extension, the area
    // an extending Crop adds is filled with the extension (background) colour.
    let bitmap = doc.mode == ColorMode::Bitmap;
    if extends && let Some(bg) = doc.background_mut() {
        let old = old_canvas.translate(dx, dy);
        for surf in background_surfaces(bg) {
            let mut px = photocraft_raster::from_rgba(&surf.format(), [extension[0], extension[1], extension[2], 1.0]);
            // A Bitmap image holds only black and white: the colour's grey is thresholded at 50 % (#17679).
            if bitmap && let Some(grey) = px.first_mut() {
                *grey = if *grey < 0.5 { 0.0 } else { 1.0 };
            }
            fill_background_extension(surf, Rect::from_xywh(0, 0, r.width(), r.height()), old, &px);
        }
    }
    if extends {
        drop_fill_caches(&mut doc.layers);
        // An extending crop needs a fresh render to expose shape geometry beyond the old canvas.
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
    } else if keep_shape_paint {
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::ClipShapeCaches);
    } else {
        // Clip the cache to the new canvas when the shape's paint placement still matches it.
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::CropShapes { translated_old_canvas: old_canvas.translate(dx, dy), dx, dy });
    }
    Ok(())
}

/// The Background's pixels and, when it is a generative layer, every variation (#17243): what
/// a change to the Background's own pixels (an extension, a cut to the canvas) reaches, so that
/// picking another variation doesn't undo it.
pub fn background_surfaces(bg: &mut Layer) -> Vec<&mut Surface> {
    let mut out: Vec<&mut Surface> = match &mut bg.generative {
        Some(g) => std::sync::Arc::make_mut(g).variations.iter_mut().collect(),
        None => Vec::new(),
    };
    if let LayerContent::Raster(surf) = &mut bg.content {
        out.push(surf);
    }
    out
}

/// Fills the area an extension adds to the Background's `canvas` (all of it outside the `old`
/// canvas, and any gap there) with `px`, under the pixels the Background already holds there:
/// those a crop with Delete Cropped Pixels off hid show again instead of being painted over (#7086).
/// Only the added strips are touched, so the cost follows the added area, not the canvas.
pub fn fill_background_extension(surf: &mut Surface, canvas: Rect, old: Rect, px: &[f32]) {
    let keep = surf.content_bounds().intersect(&old).intersect(&canvas);
    let strips = if keep.is_empty() {
        vec![canvas]
    } else {
        vec![
            Rect::new(canvas.x0, canvas.y0, canvas.x1, keep.y0),
            Rect::new(canvas.x0, keep.y1, canvas.x1, canvas.y1),
            Rect::new(canvas.x0, keep.y0, keep.x0, keep.y1),
            Rect::new(keep.x1, keep.y0, canvas.x1, keep.y1),
        ]
    };
    let n = surf.channels();
    let a = n.saturating_sub(1);
    let pa = px.get(a).copied().unwrap_or(1.0);
    // The Background's own pixels over `px` (source-over).
    let over = |d: &mut [f32]| {
        for p in d.chunks_exact_mut(n) {
            let ta = p.get(a).copied().unwrap_or(0.0);
            let oa = ta + pa * (1.0 - ta);
            for (c, &f) in p.iter_mut().zip(px).take(a) {
                *c = if oa > 0.0 { (*c * ta + f * pa * (1.0 - ta)) / oa } else { 0.0 };
            }
            if let Some(alpha) = p.get_mut(a) {
                *alpha = oa;
            }
        }
    };
    // Without an alpha channel hidden pixels can't be told from empty ones: fill the strips.
    let fmt = surf.format();
    for strip in strips.into_iter().filter(|r| !r.is_empty()) {
        if !fmt.alpha || !surf.has_tiles_in(strip) {
            surf.fill_rect(strip, px);
            continue;
        }
        // Tile by tile, only the tiles the Background holds there: the rest of the strip shows
        // the default pixel over `px`. Neither the strip nor the box around those tiles is
        // read whole (a 300000 px square is hundreds of gigabytes), and a tile many places share
        // (a plain fill) is blended once and shared again.
        let held: Vec<(photocraft_geom::TileCoord, std::sync::Arc<photocraft_raster::Tile>)> =
            surf.tiles().filter(|(c, _)| !c.rect().intersect(&strip).is_empty()).map(|(c, t)| (*c, t.clone())).collect();
        // What the Background shows where it holds no tile is its default pixel (opaque white
        // after some imports), over `px` like the rest.
        let mut base = surf.default_pixel();
        over(&mut base);
        surf.fill_rect(strip, &base);
        let mut blended: std::collections::HashMap<*const photocraft_raster::Tile, std::sync::Arc<photocraft_raster::Tile>> = std::collections::HashMap::new();
        for (c, tile) in held {
            let whole = c.rect();
            let part = whole.intersect(&strip);
            if part == whole
                && let Some(done) = blended.get(&std::sync::Arc::as_ptr(&tile))
            {
                surf.put_tiles([(c, done.clone())]);
                continue;
            }
            let key = std::sync::Arc::as_ptr(&tile);
            let mut one = Surface::new(fmt);
            one.put_tiles([(c, tile)]);
            let mut d = one.read_region(part);
            over(&mut d);
            if part == whole {
                one.write_region(whole, &d);
                if let Some((_, done)) = one.take_tiles(whole).into_iter().next() {
                    blended.insert(key, done.clone());
                    surf.put_tiles([(c, done)]);
                }
            } else {
                surf.write_region(part, &d);
            }
        }
    }
}

/// The nine documented canvas-size anchors, in the order the command lists them, each mapped to
/// its (x, y) factor (0.0 = top/left edge, 0.5 = centre, 1.0 = bottom/right edge).
const ANCHORS: [(&str, (f64, f64)); 9] = [
    ("topLeft", (0.0, 0.0)),
    ("top", (0.5, 0.0)),
    ("topRight", (1.0, 0.0)),
    ("left", (0.0, 0.5)),
    ("center", (0.5, 0.5)),
    ("right", (1.0, 0.5)),
    ("bottomLeft", (0.0, 1.0)),
    ("bottom", (0.5, 1.0)),
    ("bottomRight", (1.0, 1.0)),
];

/// Resolves an anchor name to its (x, y) factors, matching the nine documented values exactly.
/// Anything else is an error naming `anchor` and listing them, rather than resolving the two axes
/// independently (which let a misspelling like `"topleft"` land between two valid anchors, #2946).
pub(crate) fn anchor_factors(cmd: &str, a: &str) -> Result<(f64, f64)> {
    ANCHORS.iter().find(|(name, _)| *name == a).map(|&(_, f)| f).ok_or_else(|| {
        let names = ANCHORS.iter().map(|&(n, _)| n).collect::<Vec<_>>().join("|");
        bad(cmd, format!("`anchor` must be one of {names}"))
    })
}

fn extension_color(s: &Session, p: &Value) -> [f32; 4] {
    match p.get("extensionColor").and_then(Value::as_str).unwrap_or("background") {
        "foreground" => s.tools.foreground,
        "white" => [1.0; 4],
        "black" => [0.0, 0.0, 0.0, 1.0],
        // The reference application's Gray: 128,128,128 (#14543). A 32-bit document holds linear
        // light, so there it is grey 128 decoded as `change_depth` decodes it (0.2159).
        "gray" => {
            let v = 128.0 / 255.0;
            let v = match s.active().map(|d| (d.doc.mode, d.doc.depth)) {
                Some((mode @ (ColorMode::Rgb | ColorMode::Grayscale), SampleType::F32)) => {
                    photocraft_compose::adjust::Transfer::for_document(mode, SampleType::U8).decode(v)
                }
                _ => v,
            };
            [v, v, v, 1.0]
        }
        "transparent" => [0.0; 4],
        hex if hex.starts_with('#') => {
            let h = hex.trim_start_matches('#');
            let c = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map_or(0.0, |v| f32::from(v) / 255.0);
            [c(0), c(2), c(4), 1.0]
        }
        _ => s.tools.background,
    }
}

/// Whether Canvas Size to `nw` x `nh` cuts the Background of `doc` to the new canvas (#14538).
fn cuts_background(doc: &Document, nw: u32, nh: u32) -> bool {
    (nw < doc.size.width || nh < doc.size.height) && doc.mode != ColorMode::Indexed && doc.artboards().is_empty() && doc.background().is_some()
}

/// Image → Canvas Size.
fn canvas_size(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (ow, oh) = (d.doc.size.width as f64, d.doc.size.height as f64);
    let relative = p.get("relative").and_then(Value::as_bool).unwrap_or(false);
    let (w, h) = if size_units(p, "image.canvasSize", &["px", "percent"])? == "percent" {
        if relative {
            // A share of each current side, added to it: 50 grows a side by half, -50 halves it.
            let delta = |key: &str, side: f64| match p.get(key).filter(|value| !value.is_null()) {
                None => Ok(0.0),
                Some(value) => value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .map(|value| value * side / 100.0)
                    .ok_or_else(|| bad("image.canvasSize", format!("`{key}` must be a number"))),
            };
            (delta("width", ow)?, delta("height", oh)?)
        } else {
            (
                scaled_dimension(p, "width", ow / 100.0, "image.canvasSize")?.unwrap_or(ow),
                scaled_dimension(p, "height", oh / 100.0, "image.canvasSize")?.unwrap_or(oh),
            )
        }
    } else {
        (
            p.get("width").and_then(Value::as_f64).unwrap_or(if relative { 0.0 } else { ow }),
            p.get("height").and_then(Value::as_f64).unwrap_or(if relative { 0.0 } else { oh }),
        )
    };
    let (nw, nh) = if relative { (ow + w, oh + h) } else { (w, h) };
    let (nw, nh) = (nw.round().clamp(1.0, 300_000.0) as u32, nh.round().clamp(1.0, 300_000.0) as u32);
    let (ax, ay) = anchor_factors("image.canvasSize", p.get("anchor").and_then(Value::as_str).unwrap_or("center"))?;
    // A result equal to the current size changes nothing and adds no history step (#14537).
    if (nw, nh) == (ow as u32, oh as u32) {
        return Ok(json!({ "width": nw, "height": nh, "offset": [0, 0] }));
    }
    // An odd change on a centred axis drops the half pixel toward zero, as the reference does (#14536).
    let dx = ((nw as f64 - ow) * ax).trunc() as i32;
    let dy = ((nh as f64 - oh) * ay).trunc() as i32;
    let ext = extension_color(s, p);
    s.set_sampler_map(photocraft_geom::Affine::translate(f64::from(dx), f64::from(dy)));
    let cuts_background = s.active().is_some_and(|d| cuts_background(&d.doc, nw, nh));
    s.set_canvas_step(CanvasStep::Canvas { offset: (dx, dy), size: Size::new(nw, nh), cut_background: cuts_background });
    s.edit("Canvas Size", |doc, _| {
        crate::canvas_geom::keeping_count_points(doc, |doc| translate_doc(doc, "image.canvasSize", dx, dy))?;
        forget_footage_places(&mut doc.layers);
        artboards_count_from_the_corner(doc, (dx, dy));
        // The reference application drops the selection when the canvas size changes (#14539);
        // a Canvas Size that keeps the size is not measured and keeps it.
        if (nw, nh) != (ow as u32, oh as u32) {
            doc.selection = None;
        }
        doc.size = Size::new(nw, nh);
        if nw > ow as u32 || nh > oh as u32 {
            drop_fill_caches(&mut doc.layers);
        }
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
        let canvas = doc.bounds();
        let old = Rect::from_xywh(dx, dy, ow as u32, oh as u32);
        // A shrink cuts the Background to the new canvas, as the reference application does
        // (#14538), so a later grow fills the whole new area with the extension colour instead of
        // bringing the cut pixels back. Normal layers keep their pixels past the canvas. Artboard
        // and Indexed Color documents were not measured and keep today's behaviour.
        if cuts_background && let Some(bg) = doc.background_mut() {
            for surf in background_surfaces(bg) {
                *surf = crop_surface(surf, canvas);
            }
        }
        // A Background cannot contain transparent pixels. When a transparent
        // extension adds canvas area, make it a normal paintable layer first.
        // A shrink or no-op resize must not silently convert the Background.
        if ext[3] == 0.0
            && (nw > ow as u32 || nh > oh as u32)
            && let Some(id) = doc.background().map(|l| l.id)
        {
            // As the other conversions of the Background: a transparent Index layer loses its nesting lock too.
            crate::extra_cmds::background_to_layer(doc, id);
        }
        // The locked Background layer is extended with the extension colour.
        if ext[3] > 0.0
            && let Some(bg) = doc.background_mut()
        {
            for surf in background_surfaces(bg) {
                let px = photocraft_raster::from_rgba(&surf.format(), ext);
                fill_background_extension(surf, canvas, old, &px);
            }
        }
        Ok(())
    })?;
    Ok(json!({ "width": nw, "height": nh, "offset": [dx, dy] }))
}

/// The largest side an explicit crop may give the canvas (the `file.new` and Canvas Size limit).
const MAX_CROP_SIDE: i32 = 300_000;

/// Image → Crop (to the selection bounds).
fn crop(s: &mut Session, p: &Value) -> Result<Value> {
    crop_with(s, p, false, false, None)
}

/// Image › Reveal All's crop: as `image.crop` with Delete Cropped Pixels off, but the Background
/// stays a Background and an RGB extension takes white (#30428).
pub(crate) fn crop_keeping_background(s: &mut Session, p: &Value) -> Result<Value> {
    crop_with(s, p, true, false, None)
}

/// A Delete Cropped Pixels off crop turns the Background into a normal layer ("Layer 0", as Layer ›
/// New › Layer from Background names it), as in Photoshop: it keeps the pixels past the canvas,
/// and an extension is transparent on every layer (#10867) but the one a synthesising crop fills
/// (#28487). Returns that layer, if there was a Background.
fn unlock_background_for_crop(doc: &mut Document) -> Option<LayerId> {
    let id = doc.background().map(|l| l.id)?;
    crate::extra_cmds::background_to_layer(doc, id);
    Some(id)
}

/// Indexed, Bitmap and Multichannel documents always delete what a crop cuts off: the reference application greys
/// Delete Cropped Pixels checked there, and a crop with it off crops as with it on (#17676).
pub fn crop_deletes_always(mode: ColorMode) -> bool {
    matches!(mode, ColorMode::Indexed | ColorMode::Bitmap | ColorMode::Multichannel)
}

/// The crop behind `image.crop` and Reveal All. `turn_bitmap` lets a turned frame (`angle`) through in a Bitmap
/// document: Crop and Straighten Photos sets it, as it turned Bitmap scans before it went through this crop, while
/// the Crop tool's turned frame stays refused there (#17678). `exact_center` is the turned frame's centre when it sits
/// between pixels (the photo Crop and Straighten found): the turn then lands the photo there, not on the rounded origin.
pub(crate) fn crop_with(s: &mut Session, p: &Value, keep_background: bool, turn_bitmap: bool, exact_center: Option<[f64; 2]>) -> Result<Value> {
    let delete = match p.get("deleteCroppedPixels") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(value)) => *value,
        Some(value) => return Err(bad("image.crop", format!("`deleteCroppedPixels` must be true or false, not {value}"))),
    };
    let delete = delete || s.active().is_some_and(|d| crop_deletes_always(d.doc.mode));
    // The Crop tool's Fill: Content-Aware Fill of what the crop uncovers (#3823).
    let content_aware = match p.get("contentAware") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(v) => return Err(bad("image.crop", format!("`contentAware` must be true or false, not {v}"))),
    };
    let unlock = !delete && !keep_background;
    // Values beyond i32 would wrap through the narrowing casts into a rectangle unrelated to
    // the numbers passed; reject them (see `commands::int_i32`).
    let given = ["x", "y", "width", "height"].into_iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
    let explicit = match (
        crate::commands::int_i32("image.crop", p, "x")?,
        crate::commands::int_i32("image.crop", p, "y")?,
        crate::commands::int_i32("image.crop", p, "width")?,
        crate::commands::int_i32("image.crop", p, "height")?,
    ) {
        (Some(x), Some(y), Some(w), Some(h)) if w > 0 && h > 0 => {
            // The new canvas size: refuse what File › New, Image Size and Canvas Size won't make,
            // before anything changes. Unbounded, a following full-canvas flatten (Trim, Duplicate
            // Merged) aborted on allocation (#960).
            if w > MAX_CROP_SIDE || h > MAX_CROP_SIDE {
                return Err(bad("image.crop", format!("{w} x {h} exceeds the {MAX_CROP_SIDE} px limit per side")));
            }
            // A far edge past i32::MAX used to saturate, silently cropping less than asked (#959).
            let end = |o: i32, len: i32, ko: &str, kl: &str| {
                o.checked_add(len)
                    .ok_or_else(|| bad("image.crop", format!("`{ko}` + `{kl}` = {} is outside the 32-bit coordinate range", i64::from(o) + i64::from(len))))
            };
            Some(Rect::new(x, y, end(x, w, "x", "width")?, end(y, h, "y", "height")?))
        }
        // A rectangle that is passed but incomplete or empty is refused: falling back to the
        // selection would crop somewhere the caller didn't ask for (#9279).
        _ if given => {
            return Err(bad(
                "image.crop",
                "`x`, `y`, `width` and `height` go together: pass all four as numbers of pixels, with `width` and `height` rounding to at least 1",
            ));
        }
        _ => None,
    };
    let target = crop_target(p)?;
    if let Some((tw, th)) = target.size {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        check_resample_budget("image.crop", &d.doc, tw, th, "")?;
    }
    if let Some(a) = crop_angle(p)? {
        let rect = explicit.ok_or_else(|| bad("image.crop", "an `angle` needs an explicit `x`, `y`, `width` and `height`"))?;
        // #17678, measured: a turned crop in a Bitmap document is refused with Image Rotation › Arbitrary's
        // alert, and nothing changes.
        if !turn_bitmap {
            crate::mode_cmds::rotate_arbitrary_enabled(s).map_err(|why| EngineError::Disabled("image.crop".into(), why))?;
        }
        return rotated_crop(s, TurnedFrame { rect, angle: a, center: exact_center }, delete, content_aware, unlock, &target);
    }
    // An explicit rectangle (the Crop tool) may extend past the canvas; a selection crop is clamped.
    let r = explicit
        .or_else(|| s.active().and_then(|d| d.doc.selection.as_ref().map(|sel| sel.content_bounds().intersect(&d.doc.bounds()))))
        .unwrap_or(Rect::EMPTY);
    if r.is_empty() {
        return Err(EngineError::Other("nothing to crop: pass x/y/width/height or make a selection".into()));
    }
    s.set_sampler_map(target.sampler_map(r));
    let extension = if keep_background && s.active().is_some_and(|d| d.doc.mode == ColorMode::Rgb) { [1.0; 4] } else { crop_extension(s) };
    // Only the Crop tool's frame (an explicit rectangle) resizes a canvas-sized artboard; a
    // selection crop leaves boards as they are.
    let tool_frame = explicit.is_some();
    let mut filled = false;
    let cut_board = tool_frame && s.active().is_some_and(|d| canvas_artboard(&d.doc).is_some());
    target.note(s, r, delete, cut_board);
    s.edit("Crop", |doc, active| {
        let original = doc.size;
        let board = if tool_frame { canvas_artboard(doc) } else { None };
        let layer_0 = if unlock { unlock_background_for_crop(doc) } else { None };
        // Another layer's content hidden in the added area makes it a plain crop (#17689).
        let content_aware = content_aware && !crate::crop_fill::hidden_content_in_added_area(doc, *active, r, layer_0);
        crop_doc(doc, "image.crop", r, delete, extension)?;
        fit_canvas_artboard(doc, board);
        // A straight crop fills all of the area past the old canvas, pixels an earlier Delete Cropped
        // Pixels off crop hid there included, as Photoshop does; only a turned frame keeps them (#8060).
        if content_aware {
            filled = crate::crop_fill::fill_uncovered(doc, *active, &crate::crop_fill::Coverage::crop(r, original.width, original.height), layer_0)?;
        }
        // crop_doc already translated the selection to the new origin.
        // Reveal All keeps hard selections when the canvas grows left, right or down.
        // A feathered mask or growth above the canvas keeps the original clearing rule.
        let keep_selection = keep_background
            && r.y0 >= 0
            && doc.selection.as_ref().is_some_and(|mask| {
                let sample = mask.format().sample;
                let hard = |bytes: &[u8]| {
                    bytes.chunks_exact(sample.bytes()).all(|value| {
                        let coverage = photocraft_color::read_sample(value, sample, 0);
                        coverage == 0.0 || coverage == 1.0
                    })
                };
                hard(mask.default_bytes()) && mask.tiles().all(|(_, tile)| hard(&tile.bytes()))
            });
        if (tool_frame || target.size.is_some()) && !keep_selection {
            doc.selection = None;
        }
        target.apply(doc)
    })?;
    if filled && let Some(st) = s.active_mut() {
        st.history.set_current_label("Content-aware Crop");
    }
    Ok(crop_result(s, json!({ "x": r.x0, "y": r.y0, "width": r.width(), "height": r.height() })))
}

/// The Crop tool's W x H x Resolution: the size (px) the cropped area is resampled to and the
/// resolution the document gets, both optional.
struct CropTarget {
    size: Option<(u32, u32)>,
    resolution: Option<f32>,
    filter: Resample,
}

impl CropTarget {
    /// As for Image Size: an Indexed Color document holds only its colour table's colours (#6019).
    fn filter_for(&self, mode: ColorMode) -> Resample {
        if mode == ColorMode::Indexed { Resample::Nearest } else { self.filter }
    }

    /// The next edit crops the active document to `rect` and applies the target.
    /// `cut_board`: the crop fits the canvas's only artboard to the frame.
    fn note(&self, s: &mut Session, rect: Rect, delete: bool, cut_board: bool) {
        let Some(mode) = s.active().map(|d| d.doc.mode) else { return };
        let resample = self.size.map(|(w, h)| (Size::new(w, h), self.filter_for(mode)));
        s.set_canvas_step(CanvasStep::Crop { rect, delete, cut_board, resample, resolution: self.resolution });
    }

    /// Applies the target to a document that has just been cropped (inside the crop's history step).
    fn apply(&self, doc: &mut Document) -> Result<()> {
        if let Some((w, h)) = self.size {
            let filter = self.filter_for(doc.mode);
            crate::canvas_geom::keeping_count_points(doc, |doc| resample_doc(doc, "image.crop", w, h, filter))?;
        }
        if let Some(r) = self.resolution {
            doc.resolution_dpi = r;
        }
        Ok(())
    }

    /// Where Color Sampler points go: shifted by the crop's origin, then scaled with the pixels
    /// when [`Self::apply`] resamples the cropped area `r` (as Image Size scales them).
    fn sampler_map(&self, r: Rect) -> photocraft_geom::Affine {
        let shift = photocraft_geom::Affine::translate(-f64::from(r.x0), -f64::from(r.y0));
        match self.size {
            Some((w, h)) if r.width() > 0 && r.height() > 0 => {
                let (sx, sy) = (f64::from(w) / f64::from(r.width()), f64::from(h) / f64::from(r.height()));
                shift.then(&photocraft_geom::Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] })
            }
            _ => shift,
        }
    }
}

/// The highest resolution (ppi) a crop may set, as for Image Size.
const MAX_CROP_RESOLUTION: f64 = 10_000.0;

/// `image.crop`'s optional `targetWidth`/`targetHeight` (whole px, both or neither), `resolution`
/// (ppi) and `resample` (as for `image.imageSize`; "none" is refused with a target size).
fn crop_target(p: &Value) -> Result<CropTarget> {
    const CMD: &str = "image.crop";
    let side = |key: &str| -> Result<Option<u32>> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            // Whole-number floats (`100.0`) count too, as for the crop rectangle.
            Some(v) => v
                .as_u64()
                .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && (0.0..=f64::from(MAX_CROP_SIDE)).contains(f)).map(|f| f as u64))
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (1..=MAX_CROP_SIDE as u32).contains(n))
                .map(Some)
                .ok_or_else(|| bad(CMD, format!("`{key}` = {v} must be a whole number of pixels from 1 to {MAX_CROP_SIDE}"))),
        }
    };
    let size = match (side("targetWidth")?, side("targetHeight")?) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => None,
        _ => return Err(bad(CMD, "`targetWidth` and `targetHeight` go together")),
    };
    let resolution = match p.get("resolution") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let r = v.as_f64().filter(|r| r.is_finite() && (1.0..=MAX_CROP_RESOLUTION).contains(r));
            Some(r.ok_or_else(|| bad(CMD, format!("`resolution` = {v} must be a number of pixels per inch from 1 to {MAX_CROP_RESOLUTION}")))? as f32)
        }
    };
    let filter = match p.get("resample") {
        None | Some(Value::Null) => Some(Resample::Bicubic),
        Some(v) => match parse_resample(v.as_str().ok_or_else(|| bad(CMD, "`resample` must be a string"))?) {
            Method::None => None,
            Method::Filter(f) => Some(f),
            // The direction is known only once the frame is: bicubic's own automatic choice.
            Method::Automatic => Some(Resample::BicubicAutomatic),
        },
    };
    let filter = match (filter, size) {
        (Some(f), _) => f,
        (None, None) => Resample::Bicubic,
        (None, Some(_)) => return Err(bad(CMD, "a `targetWidth` x `targetHeight` crop needs resampling: `resample` can't be \"none\"")),
    };
    Ok(CropTarget { size, resolution, filter })
}

/// A crop's result: the frame it cropped to, plus the document's size and resolution afterwards.
fn crop_result(s: &Session, mut frame: Value) -> Value {
    if let (Some(d), Some(o)) = (s.active(), frame.as_object_mut()) {
        o.insert("documentWidth".into(), json!(d.doc.size.width));
        o.insert("documentHeight".into(), json!(d.doc.size.height));
        o.insert("resolution".into(), json!(d.doc.resolution_dpi));
    }
    frame
}

/// The largest crop angle accepted (degrees), as for Image Rotation › Arbitrary.
const MAX_CROP_ANGLE: f64 = 3600.0;

/// `image.crop`'s optional `angle` in degrees, normalised to (-180, 180]; `None` when it is absent,
/// null or (after normalising) zero, so an unrotated crop takes the plain, resampling-free path.
fn crop_angle(p: &Value) -> Result<Option<f64>> {
    let a = match p.get("angle") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_f64().ok_or_else(|| bad("image.crop", "`angle` must be a number of degrees"))?,
    };
    if !a.is_finite() || a.abs() > MAX_CROP_ANGLE {
        return Err(bad("image.crop", format!("`angle` must be a finite number of degrees within ±{MAX_CROP_ANGLE}")));
    }
    let a = a.rem_euclid(360.0);
    let a = if a > 180.0 { a - 360.0 } else { a };
    Ok((a.abs() >= 1e-9).then_some(a))
}

/// A turned crop's frame: `rect` (document px) turned by `angle` degrees about its centre, which is the middle of `rect`
/// unless `center` gives a frame that sits between pixels (a photo the scan found). Then the turned image moves by the
/// fraction the rounded origin leaves, so the photo is resampled once, at its exact place (#29935).
struct TurnedFrame {
    rect: Rect,
    angle: f64,
    center: Option<[f64; 2]>,
}

/// The Crop tool's rotated frame: `r` (document px) turned clockwise on screen by `angle` degrees
/// about its centre. The document is rotated counter-clockwise by `angle` (Image Rotation ›
/// Arbitrary: the canvas grows to fit, the Background fills what the rotation uncovers with the
/// background colour, other layers keep transparency there and every pixel of theirs), which makes
/// the frame upright, then cropped to it (`deleteCroppedPixels` as for an unrotated crop), all in
/// one undo step. With `content_aware`, the corners the rotation uncovers (and any area past the
/// rotated image) are then filled from their surroundings, in the same step (#3823). With `unlock`
/// the Background becomes a normal layer before the turn, so it turns like the others, keeping its
/// overhang and leaving the uncovered corners transparent (#10867), unless the fill goes to it.
fn rotated_crop(s: &mut Session, frame: TurnedFrame, delete: bool, content_aware: bool, unlock: bool, crop_target: &CropTarget) -> Result<Value> {
    const CMD: &str = "image.crop";
    let TurnedFrame { rect: r, angle, center } = frame;
    let size = s.active().ok_or(EngineError::NoDocument)?.doc.size;
    let (w, h) = (f64::from(r.width()), f64::from(r.height()));
    let [cx, cy] = center.unwrap_or([f64::from(r.x0) + w / 2.0, f64::from(r.y0) + h / 2.0]);
    // Where the frame's centre lands: the rotation `image.rotation.arbitrary` applies, clockwise
    // by `-angle` (x' = c·x − s·y, y' = s·x + c·y) about the old and new canvas centres.
    let new = crate::mode_cmds::rotated_size(size, -angle);
    let (sn, cs) = (-angle).to_radians().sin_cos();
    let (dx, dy) = (cx - f64::from(size.width) / 2.0, cy - f64::from(size.height) / 2.0);
    let (ncx, ncy) = (f64::from(new.width) / 2.0 + cs * dx - sn * dy, f64::from(new.height) / 2.0 + sn * dx + cs * dy);
    let (x, y) = ((ncx - w / 2.0).round(), (ncy - h / 2.0).round());
    // An exact centre keeps what the rounded origin took off it, as a move of the turned image.
    let shift = if center.is_some() && x.is_finite() && y.is_finite() { [x + w / 2.0 - ncx, y + h / 2.0 - ncy] } else { [0.0; 2] };
    let far = || bad(CMD, "the rotated frame is outside the 32-bit coordinate range");
    let limit = f64::from(i32::MAX / 2);
    if !(x.is_finite() && y.is_finite()) || x.abs() > limit || y.abs() > limit {
        return Err(far());
    }
    let (x, y) = (x as i32, y as i32);
    let end = |o: i32, len: u32| i32::try_from(len).ok().and_then(|l| o.checked_add(l));
    let (Some(x1), Some(y1)) = (end(x, r.width()), end(y, r.height())) else { return Err(far()) };
    let target = Rect::new(x, y, x1, y1);
    // The cropped canvas back to the original document: undo the crop's offset, then the rotation
    // (x = c·(x' − nx) + s·(y' − ny) + cx, y = −s·(x' − nx) + c·(y' − ny) + cy).
    let (ox, oy) = (f64::from(target.x0) - f64::from(new.width) / 2.0 - shift[0], f64::from(target.y0) - f64::from(new.height) / 2.0 - shift[1]);
    let (ocx, ocy) = (f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
    let coverage = crate::crop_fill::Coverage {
        map: [cs, sn, -sn, cs, cs * ox + sn * oy + ocx, -sn * ox + cs * oy + ocy],
        width: f64::from(size.width),
        height: f64::from(size.height),
        rotated: true,
        held: None,
    };
    // The pixels before the turn: under a turned frame a Delete Cropped Pixels off crop's hidden ones
    // count as image, as in Photoshop (a straight crop fills over them) (#8060).
    let coverage = if content_aware {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        coverage.holding(&d.doc, d.active_layer)
    } else {
        coverage
    };
    // The canvas board, found before the turn, fits the frame as in a straight crop.
    let board = s.active().and_then(|d| canvas_artboard(&d.doc));
    let mut filled = false;
    crate::analysis_cmds::compound(s, "Crop", |s| {
        // Pixels the crop deletes needn't be turned first: keeping only what lands in the frame
        // makes the rotation cost the frame's size, not the canvas's (a small turned crop of a
        // 10 MP photo took over half a second).
        if delete {
            let keep = turned_crop_source(size, new, angle, target, shift);
            s.set_canvas_step(CanvasStep::Keep(keep));
            s.edit("Crop", |doc, _| {
                keep_area(doc, keep);
                // The crop drops the selection anyway.
                doc.selection = None;
                Ok(())
            })?;
        }
        let layer_0 = if unlock { s.edit("Crop", |doc, _| Ok(unlock_background_for_crop(doc)))? } else { None };
        // An Indexed document keeps to its colour table: the turn takes the nearest pixel, and the
        // corners it uncovers get the border's palette colour (#17677).
        let extension = crop_extension(s);
        let indexed = s.active().is_some_and(|d| d.doc.mode == ColorMode::Indexed);
        let interpolation = if indexed { "nearest" } else { "bicubic" };
        let background = std::mem::replace(&mut s.tools.background, extension);
        let turned =
            crate::mode_cmds::rotate_arbitrary_shifted(s, &json!({"angle": angle, "direction": "ccw", "interpolation": interpolation}), false, false, shift);
        s.tools.background = background;
        turned?;
        // Color Sampler points follow the crop's origin shift too (the rotation moved them above).
        s.set_sampler_map(crop_target.sampler_map(target));
        crop_target.note(s, target, delete, board.is_some());
        s.edit("Crop", |doc, active| {
            crop_doc(doc, CMD, target, delete, extension)?;
            fit_canvas_artboard(doc, board);
            if content_aware {
                filled = crate::crop_fill::fill_uncovered(doc, *active, &coverage, layer_0)?;
            }
            doc.selection = None;
            crop_target.apply(doc)
        })
    })?;
    if filled && let Some(st) = s.active_mut() {
        st.history.set_current_label("Content-aware Crop");
    }
    Ok(crop_result(s, json!({ "x": r.x0, "y": r.y0, "width": r.width(), "height": r.height(), "angle": angle })))
}

/// The colour a crop fills the area past the canvas with: the background colour, or on an Indexed
/// Color document the colour table's opaque entry nearest to it (Euclidean RGB, a tie to the lower
/// index), so the table keeps its entries (#17677).
fn crop_extension(s: &Session) -> [f32; 4] {
    let bg = s.tools.background;
    let Some(table) = s.active().filter(|d| d.doc.mode == ColorMode::Indexed).and_then(|d| d.doc.color_table.as_ref()) else {
        return bg;
    };
    if table.colors.is_empty() {
        return bg;
    }
    let [r, g, b] = table.rgb(table.nearest_paint([bg[0], bg[1], bg[2]]));
    [r, g, b, bg[3]]
}

/// The pixels a turned crop reads, in document coordinates before the turn: the source of the
/// `target` frame (on the `new` canvas the rotation by `-angle` makes of `old`), grown by the widest
/// interpolation kernel's reach so every sample the frame's pixels take is kept. `shift`: the turned image's move.
fn turned_crop_source(old: Size, new: Size, angle: f64, target: Rect, shift: [f64; 2]) -> Rect {
    const KERNEL_REACH: f64 = 4.0;
    // The inverse of `rotate_arbitrary`'s map: x = c·u + s·v + cx, y = −s·u + c·v + cy, where
    // (u, v) is the point relative to the new canvas's centre.
    let (sn, cs) = (-angle).to_radians().sin_cos();
    let (cx, cy) = (f64::from(old.width) / 2.0, f64::from(old.height) / 2.0);
    let (nx, ny) = (f64::from(new.width) / 2.0, f64::from(new.height) / 2.0);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (px, py) in [(target.x0, target.y0), (target.x1, target.y0), (target.x0, target.y1), (target.x1, target.y1)] {
        let (u, v) = (f64::from(px) - nx - shift[0], f64::from(py) - ny - shift[1]);
        let (x, y) = (cs * u + sn * v + cx, -sn * u + cs * v + cy);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    // `as` saturates: a frame near the coordinate limits keeps more, never less.
    Rect::new((x0 - KERNEL_REACH).floor() as i32, (y0 - KERNEL_REACH).floor() as i32, (x1 + KERNEL_REACH).ceil() as i32, (y1 + KERNEL_REACH).ceil() as i32)
}

/// Whether Trim refuses Transparent pixels in `doc`: a visible Background covers the canvas, so the reference
/// application greys the choice and refuses it from a script (#26687). An ordinary bottom layer with its transparency
/// and position locked looks like a Background, but it still trims where it can leave a margin of the flattened image
/// clear: with a pixel inside the canvas that is clear (pixels outside it do not count), opacity or fill below full,
/// a layer or vector mask, or Blend If.
pub fn trim_transparent_refused(doc: &photocraft_doc::Document) -> bool {
    doc.background().is_some_and(|background| {
        background.visible
            && background.opacity >= 1.0
            && background.fill_opacity >= 1.0
            && !photocraft_compose::blend_if_active(background, doc.mode)
            && background.mask.is_none()
            && background.vector_mask.is_none()
            && background.surface().is_some_and(|surface| covers_canvas(surface, doc.bounds()))
    })
}

/// Whether no pixel of `surface` inside `canvas` is clear. Pixels outside the canvas are not looked at: a crop that
/// keeps them leaves them in the layer, but the flattened image only has the canvas. Reads one tile at a time, and
/// decodes a tile that lies wholly inside the canvas once however many places share it (a solid fill is one shared
/// tile), and a missing tile (the default pixel throughout) by one pixel.
fn covers_canvas(surface: &Surface, canvas: Rect) -> bool {
    if !surface.format().alpha {
        return true;
    }
    if surface.tile_count() == 0 {
        return !surface.default_is_clear();
    }
    // A clear default with the covered pixels short of the canvas, off-canvas ones included, already settles it.
    if surface.default_is_clear() && !surface.covered_bounds().contains_rect(&canvas) {
        return false;
    }
    let mut pixels = Vec::new();
    let mut shared: std::collections::HashMap<*const photocraft_raster::Tile, bool> = std::collections::HashMap::new();
    let mut missing: Option<bool> = None;
    canvas.tiles().all(|coord| {
        let part = coord.rect().intersect(&canvas);
        let mut covered = |part: Rect| {
            pixels.clear();
            pixels.resize(part.width() as usize * part.height() as usize, [0.0; 4]);
            surface.read_rgba_into(part, &mut pixels);
            pixels.iter().all(|pixel| pixel[3] > 0.0)
        };
        match surface.tile(coord) {
            None => *missing.get_or_insert_with(|| covered(Rect::new(part.x0, part.y0, part.x0 + 1, part.y0 + 1))),
            Some(tile) if part == coord.rect() => *shared.entry(std::sync::Arc::as_ptr(tile)).or_insert_with(|| covered(part)),
            Some(_) => covered(part),
        }
    })
}

/// Maximum width of a single horizontal render chunk in [`scan_trim_subrect`], keeping every band
/// within ~[`photocraft_compose::BAND_PIXELS`] even on ultra-wide panoramas.
const TRIM_MAX_CHUNK_WIDTH: i32 = 16_384;
/// Default width of a vertical edge strip when scanning inward from the left or right edge.
const TRIM_STRIP_WIDTH: i32 = 256;

fn union_non_empty(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    }
}

/// Renders one canvas pixel through the same compositing path as [`photocraft_compose::flatten`].
fn render_trim_pixel(doc: &Document, x: i32, y: i32) -> Result<[f32; 4]> {
    let mut out = None;
    let rect = Rect::from_xywh(x, y, 1, 1);
    photocraft_compose::try_render_bands(doc, rect, 0, |band| -> std::result::Result<(), Infallible> {
        if let Some(&px) = band.px.first() {
            out = Some(px);
        }
        Ok(())
    })
    .map_err(|error| match error {
        photocraft_compose::RenderBandsError::Allocation(error) => EngineError::Other(format!("could not trim document: {error}")),
        photocraft_compose::RenderBandsError::Sink(never) => match never {},
    })?;
    out.ok_or_else(|| EngineError::Other("could not trim document: compositor returned no pixel".into()))
}

/// Scans `rect` in bounded horizontal chunks and bands, returning the tight bounding box of all
/// pixels satisfying `differs` (or [`Rect::EMPTY`] when none qualify).
fn scan_trim_subrect(doc: &Document, rect: Rect, chunk_w: i32, band_rows: i32, differs: &impl Fn([f32; 4]) -> bool) -> Result<Rect> {
    if rect.is_empty() {
        return Ok(Rect::EMPTY);
    }
    let chunk_w = chunk_w.max(1);
    let mut found = Rect::EMPTY;
    let mut x = rect.x0;
    while x < rect.x1 {
        let x1 = x.saturating_add(chunk_w).min(rect.x1);
        let chunk = Rect::new(x, rect.y0, x1, rect.y1);
        photocraft_compose::try_render_bands(doc, chunk, band_rows, |band| -> std::result::Result<(), Infallible> {
            let w = band.rect.width() as usize;
            if w == 0 {
                return Ok(());
            }
            for (row_idx, row) in band.px.chunks_exact(w).enumerate() {
                let Some(first_x) = row.iter().position(|&q| differs(q)) else {
                    continue;
                };
                let last_x = row.iter().rposition(|&q| differs(q)).unwrap_or(first_x);
                let y = band.rect.y0 + row_idx as i32;
                let row_rect = Rect::new(band.rect.x0 + first_x as i32, y, band.rect.x0 + last_x as i32 + 1, y + 1);
                found = union_non_empty(found, row_rect);
            }
            Ok(())
        })
        .map_err(|error| match error {
            photocraft_compose::RenderBandsError::Allocation(error) => EngineError::Other(format!("could not trim document: {error}")),
            photocraft_compose::RenderBandsError::Sink(never) => match never {},
        })?;
        x = x1;
    }
    Ok(found)
}

/// Chunk, band and strip sizes for [`find_trim_bounds`].
#[derive(Clone, Copy)]
struct TrimScanLayout {
    chunk_w: i32,
    band_h: i32,
    strip_w: i32,
    band_rows: i32,
}

impl TrimScanLayout {
    fn for_canvas(canvas: Rect) -> Self {
        let band_h = photocraft_compose::band_rows_for(canvas.width().min(TRIM_MAX_CHUNK_WIDTH as u32), 0);
        Self { chunk_w: TRIM_MAX_CHUNK_WIDTH, band_h, strip_w: TRIM_STRIP_WIDTH, band_rows: 0 }
    }
}

/// Scans `area` inward from the requested sides `(left, top, right, bottom)` in bounded bands and
/// strips, stopping each edge scan as soon as a qualifying pixel is found.
fn scan_trim_edges(doc: &Document, area: Rect, sides: [bool; 4], layout: TrimScanLayout, differs: &impl Fn([f32; 4]) -> bool) -> Result<Rect> {
    let [left, top, right, bottom] = sides;
    if area.is_empty() || !(left || top || right || bottom) {
        return Ok(Rect::EMPTY);
    }
    let band_h = layout.band_h.max(1);
    let strip_w = layout.strip_w.max(1);
    let mut found = Rect::EMPTY;

    if top || bottom {
        let mut top_scanned_y1 = area.y0;
        if top {
            let mut y = area.y0;
            while y < area.y1 {
                let y1 = y.saturating_add(band_h).min(area.y1);
                let part = scan_trim_subrect(doc, Rect::new(area.x0, y, area.x1, y1), layout.chunk_w, layout.band_rows, differs)?;
                top_scanned_y1 = y1;
                if !part.is_empty() {
                    found = union_non_empty(found, part);
                    break;
                }
                y = y1;
            }
            if found.is_empty() {
                return Ok(Rect::EMPTY);
            }
        }
        if bottom {
            let stop_y = if top { top_scanned_y1 } else { area.y0 };
            let mut y1 = area.y1;
            while y1 > stop_y {
                let y0 = y1.saturating_sub(band_h).max(stop_y);
                let part = scan_trim_subrect(doc, Rect::new(area.x0, y0, area.x1, y1), layout.chunk_w, layout.band_rows, differs)?;
                if !part.is_empty() {
                    found = union_non_empty(found, part);
                    break;
                }
                y1 = y0;
            }
            if found.is_empty() {
                return Ok(Rect::EMPTY);
            }
        }
        let v_y0 = if top { found.y0 } else { area.y0 };
        let v_y1 = if bottom { found.y1 } else { area.y1 };
        if left {
            let mut x0 = area.x0;
            while x0 < found.x0 {
                let x1 = x0.saturating_add(strip_w).min(found.x0);
                let part = scan_trim_subrect(doc, Rect::new(x0, v_y0, x1, v_y1), layout.chunk_w, layout.band_rows, differs)?;
                if !part.is_empty() {
                    found = union_non_empty(found, part);
                    break;
                }
                x0 = x1;
            }
        }
        if right {
            let mut x1 = area.x1;
            while x1 > found.x1 {
                let x0 = x1.saturating_sub(strip_w).max(found.x1);
                let part = scan_trim_subrect(doc, Rect::new(x0, v_y0, x1, v_y1), layout.chunk_w, layout.band_rows, differs)?;
                if !part.is_empty() {
                    found = union_non_empty(found, part);
                    break;
                }
                x1 = x0;
            }
        }
        return Ok(found);
    }

    // Only horizontal sides (`left` and/or `right`) requested.
    let mut left_scanned_x1 = area.x0;
    if left {
        let mut x0 = area.x0;
        while x0 < area.x1 {
            let x1 = x0.saturating_add(strip_w).min(area.x1);
            let part = scan_trim_subrect(doc, Rect::new(x0, area.y0, x1, area.y1), layout.chunk_w, layout.band_rows, differs)?;
            left_scanned_x1 = x1;
            if !part.is_empty() {
                found = union_non_empty(found, part);
                break;
            }
            x0 = x1;
        }
        if found.is_empty() {
            return Ok(Rect::EMPTY);
        }
    }
    if right {
        let stop_x = if left { left_scanned_x1 } else { area.x0 };
        let mut x1 = area.x1;
        while x1 > stop_x {
            let x0 = x1.saturating_sub(strip_w).max(stop_x);
            let part = scan_trim_subrect(doc, Rect::new(x0, area.y0, x1, area.y1), layout.chunk_w, layout.band_rows, differs)?;
            if !part.is_empty() {
                found = union_non_empty(found, part);
                break;
            }
            x1 = x0;
        }
    }
    Ok(found)
}

/// Whether every pixel of `s` inside `canvas` holds the same encoded bytes.
/// Decodes each shared tile at most once per clipped local rect and stops on the first differing
/// pixel or tile.
fn surface_is_uniform_over(s: &Surface, canvas: Rect) -> bool {
    if s.tile_count() == 0 {
        return true;
    }
    let bpp = s.default_bytes().len().max(1);
    let mut verified: HashSet<(*const photocraft_raster::Tile, u8, u8, u8, u8)> = HashSet::new();
    let mut expected: Option<Box<[u8]>> = None;
    for coord in canvas.tiles() {
        let tile_rect = coord.rect();
        let part = tile_rect.intersect(&canvas);
        if part.is_empty() {
            continue;
        }
        match s.tile(coord) {
            None => {
                let def = s.default_bytes();
                match &expected {
                    None => expected = Some(Box::from(def)),
                    Some(prev) if prev.as_ref() != def => return false,
                    Some(_) => {}
                }
            }
            Some(tile) => {
                let tile_w = tile_rect.width() as usize;
                let lx0 = (part.x0 - tile_rect.x0) as usize;
                let ly0 = (part.y0 - tile_rect.y0) as usize;
                let lx1 = (part.x1 - tile_rect.x0) as usize;
                let ly1 = (part.y1 - tile_rect.y0) as usize;
                let key = (std::sync::Arc::as_ptr(tile), lx0 as u8, ly0 as u8, lx1 as u8, ly1 as u8);
                if verified.contains(&key) {
                    continue;
                }
                let bytes = tile.bytes();
                let mut tile_first: Option<&[u8]> = None;
                for y in ly0..ly1 {
                    let row_start = (y * tile_w + lx0) * bpp;
                    let row_end = (y * tile_w + lx1) * bpp;
                    let Some(row) = bytes.get(row_start..row_end) else {
                        return false;
                    };
                    for px in row.chunks_exact(bpp) {
                        match (tile_first, &expected) {
                            (None, Some(prev)) if prev.as_ref() != px => return false,
                            (None, _) => tile_first = Some(px),
                            (Some(first), _) if first != px => return false,
                            (Some(_), _) => {}
                        }
                    }
                }
                let Some(first) = tile_first else {
                    return false;
                };
                if expected.is_none() {
                    expected = Some(Box::from(first));
                }
                verified.insert(key);
            }
        }
    }
    true
}

/// When every visible layer in `doc` composites strictly per-pixel from raster surfaces (no
/// Multichannel spot backdrop, effects, enabled vector mask, frame, video, Dissolve blend,
/// feathered mask, artboard, fill, text, shape, smart object, adjustment or filter layer), returns
/// a sub-rectangle `u` strictly smaller than `canvas` such that every pixel in `canvas \ u` has
/// identical inputs on every surface and therefore composites to one colour. Returns `None` when
/// no such reduction applies.
fn trim_non_uniform_area(doc: &Document, canvas: Rect) -> Option<Rect> {
    if doc.mode == ColorMode::Multichannel {
        return None;
    }
    fn collect<'a>(layers: &'a [Layer], out: &mut Vec<&'a Surface>) -> bool {
        for l in layers.iter().filter(|l| l.visible) {
            if !l.effects.items.is_empty()
                || l.vector_mask.as_ref().is_some_and(|m| m.enabled)
                || l.frame.is_some()
                || l.video.is_some()
                || l.blend == BlendMode::Dissolve
            {
                return false;
            }
            if let Some(m) = l.mask.as_ref().filter(|m| m.enabled) {
                if m.feather != 0.0 {
                    return false;
                }
                out.push(&m.surface);
            }
            match &l.content {
                LayerContent::Raster(s) => out.push(s),
                LayerContent::Group(g) if g.artboard.is_none() => {
                    if !collect(&g.children, out) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }
    let mut surfaces = Vec::new();
    if !collect(&doc.layers, &mut surfaces) {
        return None;
    }
    let mut area = Rect::EMPTY;
    for s in surfaces {
        if s.tile_count() == 0 {
            continue;
        }
        let covered = s.covered_bounds().intersect(&canvas);
        if covered.is_empty() {
            continue;
        }
        if covered != canvas {
            area = union_non_empty(area, covered);
            if area == canvas {
                return None;
            }
        } else if !surface_is_uniform_over(s, canvas) {
            return None;
        }
    }
    Some(area)
}

/// Computes the qualifying trim bounds of `doc` for `based_on` and `sides` (`[left, top, right,
/// bottom]`) using bounded chunks/bands/strips. Returns [`Rect::EMPTY`] when no pixel qualifies.
fn find_trim_bounds(doc: &Document, based_on: Option<&str>, sides: [bool; 4], layout: TrimScanLayout, use_uniform_shortcut: bool) -> Result<Rect> {
    let canvas = doc.bounds();
    if canvas.is_empty() {
        return Ok(Rect::EMPTY);
    }
    let reference = match based_on {
        Some("topLeft") => Some(render_trim_pixel(doc, canvas.x0, canvas.y0)?),
        Some("bottomRight") => Some(render_trim_pixel(doc, canvas.x1 - 1, canvas.y1 - 1)?),
        _ => None,
    };
    // Transparency is judged on the image as stored at its depth: alpha under half a step rounds to 0.
    let half_step = match doc.depth {
        SampleType::U8 => Some(0.5 / 255.0),
        SampleType::U16 => Some(0.5 / 65535.0),
        SampleType::F32 => None,
    };
    let differs = |q: [f32; 4]| match reference {
        None => half_step.map_or(q[3] > 0.0, |h| q[3] >= h),
        Some(r) => (0..4).any(|c| (q[c] * q[3] - r[c] * r[3]).abs() > 0.5 / 255.0 || (c == 3 && (q[3] - r[3]).abs() > 0.5 / 255.0)),
    };

    if use_uniform_shortcut && let Some(u) = trim_non_uniform_area(doc, canvas) {
        let (sx, sy) = if u.is_empty() || u.y0 > canvas.y0 {
            (canvas.x0, canvas.y0)
        } else if u.y1 < canvas.y1 {
            (canvas.x0, canvas.y1 - 1)
        } else if u.x0 > canvas.x0 {
            (canvas.x0, canvas.y0)
        } else {
            (canvas.x1 - 1, canvas.y0)
        };
        let outside_px = render_trim_pixel(doc, sx, sy)?;
        if !differs(outside_px) {
            return if u.is_empty() { Ok(Rect::EMPTY) } else { scan_trim_edges(doc, u, sides, layout, &differs) };
        }
        if u.is_empty() {
            return Ok(canvas);
        }
        let mut outside = Rect::EMPTY;
        if u.y0 > canvas.y0 {
            outside = union_non_empty(outside, Rect::new(canvas.x0, canvas.y0, canvas.x1, u.y0));
        }
        if u.y1 < canvas.y1 {
            outside = union_non_empty(outside, Rect::new(canvas.x0, u.y1, canvas.x1, canvas.y1));
        }
        if u.x0 > canvas.x0 {
            outside = union_non_empty(outside, Rect::new(canvas.x0, canvas.y0, u.x0, canvas.y1));
        }
        if u.x1 < canvas.x1 {
            outside = union_non_empty(outside, Rect::new(u.x1, canvas.y0, canvas.x1, canvas.y1));
        }
        let [left, top, right, bottom] = sides;
        let need = [left && outside.x0 > canvas.x0, top && outside.y0 > canvas.y0, right && outside.x1 < canvas.x1, bottom && outside.y1 < canvas.y1];
        if need.iter().any(|&v| v) {
            let inside = scan_trim_edges(doc, u, need, layout, &differs)?;
            return Ok(union_non_empty(outside, inside));
        }
        return Ok(outside);
    }

    scan_trim_edges(doc, canvas, sides, layout, &differs)
}

/// Whether `based_on` (Trim's `basedOn`) names one of the two pixel colour choices. Any other value, or none, is
/// judged by transparency, as [`trim`] does.
fn trim_based_on_pixel_colour(based_on: Option<&str>) -> bool {
    matches!(based_on, Some("topLeft" | "bottomRight"))
}

/// Refuses Trim based on Transparent pixels (the default, and what any `basedOn` other than the two pixel colour
/// choices means) where [`trim_transparent_refused`] says so. `admit` asks too, before a floating selection drops,
/// so a refused Trim leaves it floating.
pub(crate) fn trim_refusal(s: &Session, p: &Value) -> Result<()> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if !trim_based_on_pixel_colour(p.get("basedOn").and_then(Value::as_str)) && trim_transparent_refused(&d.doc) {
        return Err(bad("image.trim", "the parameters are not valid at this time: Transparent pixels is unavailable while a Background layer is visible"));
    }
    Ok(())
}

/// Image → Trim.
fn trim(s: &mut Session, p: &Value) -> Result<Value> {
    trim_refusal(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let bounds = |r: Rect| json!({ "x": r.x0, "y": r.y0, "width": r.width(), "height": r.height() });
    let sides @ [left, top, right, bottom] = ["left", "top", "right", "bottom"].map(|k| p.get(k).and_then(Value::as_bool).unwrap_or(true));
    if !(left || top || right || bottom) || canvas.is_empty() {
        return Ok(bounds(canvas));
    }
    let based_on = p.get("basedOn").and_then(Value::as_str);
    let b = find_trim_bounds(&d.doc, based_on, sides, TrimScanLayout::for_canvas(canvas), true)?;
    // No qualifying pixels is a no-op. Detected content spanning the canvas still records Trim.
    if b.is_empty() {
        return Ok(bounds(canvas));
    }
    let r = Rect::new(
        if left { b.x0 } else { canvas.x0 },
        if top { b.y0 } else { canvas.y0 },
        if right { b.x1 } else { canvas.x1 },
        if bottom { b.y1 } else { canvas.y1 },
    );
    s.set_sampler_map(photocraft_geom::Affine::translate(-f64::from(r.x0), -f64::from(r.y0)));
    let extension = s.tools.background;
    s.set_canvas_step(CanvasStep::Crop { rect: r, delete: true, cut_board: false, resample: None, resolution: None });
    s.edit("Trim", |doc, _| crop_doc(doc, "image.trim", r, true, extension))?;
    Ok(bounds(r))
}

/// Image → Mode → colour model, through the CMS (see [`crate::color_cmds::convert_mode`]).
fn convert_mode(s: &mut Session, mode: ColorMode, p: &Value) -> Result<Value> {
    crate::color_cmds::convert_mode(s, mode, p)
}

/// The Image › Mode entries that discard adjustment layers of an RGB 8-bit document.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiscardingMode {
    Grayscale,
    Cmyk,
    Lab,
    Bits32,
}

impl DiscardingMode {
    pub(crate) fn of(mode: ColorMode) -> Option<Self> {
        match mode {
            ColorMode::Grayscale => Some(Self::Grayscale),
            ColorMode::Cmyk => Some(Self::Cmyk),
            ColorMode::Lab => Some(Self::Lab),
            _ => None,
        }
    }

    /// The adjustment kinds the reference application discards on the way to this mode (#28454). CMYK and Lab also drop
    /// kinds that can be made there afterwards. Grain is left to #19669.
    fn discards(self, adjustment: &Adjustment) -> bool {
        use Adjustment as A;
        match adjustment {
            A::Vibrance { .. } | A::ClarityDehaze { .. } => true,
            A::HueSaturation { .. } | A::BlackWhite { .. } | A::ChannelMixer { .. } | A::ColorLookup { .. } => self != Self::Bits32,
            A::ColorBalance { .. } | A::SelectiveColor { .. } => matches!(self, Self::Grayscale | Self::Lab),
            A::Levels { .. } | A::Curves { .. } | A::Exposure { .. } => matches!(self, Self::Cmyk | Self::Lab),
            A::PhotoFilter { .. } => self == Self::Grayscale,
            A::Invert | A::Posterize { .. } | A::Threshold { .. } | A::GradientMap { .. } => self == Self::Bits32,
            _ => false,
        }
    }

    /// Whether `layer` itself is discarded. In a group, which was not measured, only Vibrance is.
    fn discards_layer(self, layer: &Layer, in_group: bool) -> bool {
        match &layer.content {
            LayerContent::Adjustment(adjustment) if in_group => matches!(adjustment, Adjustment::Vibrance { .. }),
            LayerContent::Adjustment(adjustment) => self.discards(adjustment),
            _ => false,
        }
    }

    fn discards_any(self, layers: &[Layer], in_group: bool) -> bool {
        layers.iter().any(|layer| self.discards_layer(layer, in_group) || layer.children().is_some_and(|children| self.discards_any(children, true)))
    }

    /// Whether converting `doc` to this mode discards a layer. Sources other than RGB 8 bit were not measured.
    pub(crate) fn discards_from(self, doc: &Document) -> bool {
        doc.mode == ColorMode::Rgb && doc.depth == SampleType::U8 && self.discards_any(&doc.layers, false)
    }
}

fn is_light(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Adjustment(Adjustment::Light { .. }))
}

/// Whether a 32-bit document does not hold `layer`, whose look is merged into the pixels beneath: a Light layer
/// (#6543), and in an RGB 8-bit document the adjustment kinds `discarded` names.
fn merged_for_float(layer: &Layer, in_group: bool, discarded: Option<DiscardingMode>) -> bool {
    is_light(layer) || discarded.is_some_and(|mode| mode.discards_layer(layer, in_group))
}

fn any_merged_for_float(layers: &[Layer], in_group: bool, discarded: Option<DiscardingMode>) -> bool {
    layers
        .iter()
        .any(|layer| merged_for_float(layer, in_group, discarded) || layer.children().is_some_and(|children| any_merged_for_float(children, true, discarded)))
}

/// What a change of `doc` to 32 bits merges into the pixels beneath: `Some` while it holds a Light layer or a layer
/// 32 Bits/Channel discards, naming the latter.
fn float_merge(doc: &Document) -> Option<Option<DiscardingMode>> {
    let target = DiscardingMode::Bits32;
    let discarded = target.discards_from(doc).then_some(target);
    any_merged_for_float(&doc.layers, false, discarded).then_some(discarded)
}

/// Whether the Image › Mode entry `command` discards adjustment layers of `doc`, so the menu asks first.
pub fn mode_change_warns_about_adjustments(doc: &Document, command: &str) -> bool {
    let mode = match command {
        "image.mode.grayscale" => DiscardingMode::Grayscale,
        "image.mode.cmyk" => DiscardingMode::Cmyk,
        "image.mode.lab" => DiscardingMode::Lab,
        "image.mode.bits32" => DiscardingMode::Bits32,
        _ => return false,
    };
    mode.discards_from(doc)
}

/// Removes the layers `mode` discards, those in groups only with `groups`.
pub(crate) fn discard_mode_adjustments(doc: &mut Document, active: &mut Option<LayerId>, mode: DiscardingMode, groups: bool) {
    discard_layers(doc, active, groups, |layer, in_group| mode.discards_layer(layer, in_group));
}

fn discard_layers(doc: &mut Document, active: &mut Option<LayerId>, groups: bool, test: impl Fn(&Layer, bool) -> bool) {
    fn discard_in(layers: &mut Vec<Layer>, test: &impl Fn(&Layer, bool) -> bool, groups: bool, in_group: bool) {
        layers.retain_mut(|layer| {
            if groups && let Some(children) = layer.children_mut() {
                discard_in(children, test, groups, true);
            }
            !test(layer, in_group)
        });
    }
    let discard = |layers: &mut Vec<Layer>| discard_in(layers, &test, groups, false);
    let parent = active.and_then(|id| doc.path_of(id)).and_then(|path| doc.layer_at(path.split_last()?.1)).map(|layer| layer.id);
    discard(&mut doc.layers);
    // No other layer becomes active, so the Adjustment Brush doesn't paint into one (#28451). In a
    // group, which was not measured, the group does.
    if active.is_some_and(|id| doc.layer(id).is_none()) {
        *active = parent;
    }
}

pub(crate) fn mode_change_flatten(p: &Value, command: &str) -> Result<bool> {
    p.get("flatten")
        .map_or(Ok(false), |value| value.as_bool().ok_or_else(|| EngineError::BadParams { cmd: command.into(), msg: "`flatten` must be true or false".into() }))
}

/// Whether `layer` shows a layer a 32-bit document does not hold.
fn shows_merged(layer: &Layer, in_group: bool, discarded: Option<DiscardingMode>) -> bool {
    layer.visible
        && (merged_for_float(layer, in_group, discarded)
            || layer.children().is_some_and(|children| children.iter().any(|child| shows_merged(child, true, discarded))))
}

fn isolated_merge_scope(layer: &Layer) -> bool {
    layer.blend != BlendMode::PassThrough && layer.frame.is_none() && matches!(&layer.content, LayerContent::Group(group) if group.artboard.is_none())
}

/// Include a whole clipping chain with its base, as the compositor does.
fn merged_backdrop_end(layers: &[Layer], in_group: bool, discarded: Option<DiscardingMode>) -> usize {
    let mut end = 0;
    let mut start = 0;
    while let Some(base) = layers.get(start) {
        let mut next = start + 1;
        while !base.clipped && layers.get(next).is_some_and(|layer| layer.clipped) {
            next += 1;
        }
        if base.visible && layers[start..next].iter().any(|layer| !isolated_merge_scope(layer) && shows_merged(layer, in_group, discarded)) {
            end = next;
        }
        start = next;
    }
    end
}

fn hidden_merge_input(layer: &mut Layer) -> bool {
    if !layer.visible {
        return true;
    }
    if let Some(children) = layer.children_mut() {
        children.retain_mut(hidden_merge_input);
        if !children.is_empty() {
            layer.visible = false;
            return true;
        }
    }
    false
}

fn contains_layer(layer: &Layer, id: LayerId) -> bool {
    layer.id == id || layer.children().is_some_and(|children| children.iter().any(|child| contains_layer(child, id)))
}

fn render_merged_backdrop(doc: &Document, layers: &[Layer], isolated: bool) -> Result<Surface> {
    let mut source = doc.clone();
    source.layers = if isolated {
        let mut group = Layer::group("", layers.to_vec());
        group.blend = BlendMode::Normal;
        vec![group].into()
    } else {
        layers.to_vec().into()
    };
    crate::color_cmds::prepare_profile_smart_layers(&mut source, false)?;
    let area = crate::pixels::layer_composite_bounds_uncropped(&source);
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(EngineError::BadParams { cmd: "image.mode.bits32".into(), msg: "the backdrop of an adjustment layer is too large to merge".into() });
    }

    // Avoid a second 8-bit quantization. change_depth still decodes the original encoded
    // colours to linear light alongside the untouched layers.
    let mut pixels = Surface::new(PixelFormat::RGBA32F);
    photocraft_compose::try_render_bands(&source, area, 0, |band| pixels.try_write_region(band.rect, band.px.as_flattened())).map_err(|error| {
        let (photocraft_compose::RenderBandsError::Allocation(error) | photocraft_compose::RenderBandsError::Sink(error)) = error;
        EngineError::Other(format!("could not merge the backdrop of an adjustment layer: {error}"))
    })?;
    pixels.prune();
    Ok(pixels)
}

/// Bake the affected backdrop in the original compositing scope. Pass-through groups can
/// change layers below them. An isolated group can be merged inside its own children instead.
fn merge_for_float(doc: &Document, layers: &mut Vec<Layer>, active: &mut Option<LayerId>, discarded: Option<DiscardingMode>, isolated: bool) -> Result<()> {
    let end = merged_backdrop_end(layers, isolated, discarded);
    if end > 0 {
        let pixels = render_merged_backdrop(doc, &layers[..end], isolated)?;
        if !pixels.content_bounds().is_empty() {
            let replaces_active = active.is_some_and(|id| layers[..end].iter().any(|layer| contains_layer(layer, id)));
            let mut merged = Layer::new("Merged", LayerContent::Raster(pixels));
            if let Some(bottom) = layers.first().filter(|layer| layer.visible && matches!(layer.content, LayerContent::Raster(_))) {
                merged.id = bottom.id;
                merged.name.clone_from(&bottom.name);
                merged.locks = bottom.locks;
                merged.label = bottom.label;
                merged.link_group = bottom.link_group;
                merged.psd_id = bottom.psd_id;
                merged.xmp.clone_from(&bottom.xmp);
            }
            let merged_id = merged.id;
            let above = layers.split_off(end);
            let keep_hidden_background = !isolated && doc.background().is_some_and(|layer| !layer.visible);
            layers.retain_mut(hidden_merge_input);
            layers.insert(usize::from(keep_hidden_background), merged);
            layers.extend(above);
            if replaces_active && active.is_some_and(|id| !layers.iter().any(|layer| contains_layer(layer, id))) {
                *active = Some(merged_id);
            }
        }
    }

    for layer in layers.iter_mut().filter(|layer| isolated_merge_scope(layer) && shows_merged(layer, isolated, discarded)) {
        if let Some(children) = layer.children_mut() {
            merge_for_float(doc, children, active, discarded, true)?;
        }
    }
    Ok(())
}

/// Image → Mode → 8/16/32 Bits/Channel.
fn convert_depth(s: &mut Session, depth: SampleType, p: &Value) -> Result<Value> {
    let (current, mode) = {
        let d = &s.active().ok_or(EngineError::NoDocument)?.doc;
        (d.depth, d.mode)
    };
    let working = crate::color_cmds::ColorExt::color(s).working(mode);
    if current == depth {
        // History::record clears redo even when an edit closure leaves the document unchanged.
        return Ok(Value::Null);
    }
    // Named after the menu item, e.g. "16 Bits/Channel", as the reference application does.
    let p = p.clone();
    let edit = move |doc: &mut Document, active: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
        let mut merged = None;
        let target = DiscardingMode::Bits32;
        if depth == SampleType::F32 && float_merge(doc).is_some() {
            if mode_change_flatten(&p, "image.mode.bits32")? {
                crate::color_cmds::flatten_for_conversion(doc, active, "image.mode.bits32")?;
            } else if p.get("flatten").is_some() && target.discards_from(doc) {
                discard_mode_adjustments(doc, active, target, false);
            }
            // Light layers are merged also after the discarded layers were removed. Left here: every discarded
            // layer without a choice, else only Vibrance in a group (#28452).
            if let Some(discarded) = float_merge(doc) {
                merged = crate::adjust_params::light_merged(doc);
                let mut layers = doc.layers.to_vec();
                merge_for_float(doc, &mut layers, active, discarded, false)?;
                doc.layers = layers.into();
                discard_layers(doc, active, true, |layer, in_group| merged_for_float(layer, in_group, discarded));
            }
        }
        change_depth_with(doc, depth, &working);
        Ok(merged)
    };
    crate::jobs::edit_job(s, &format!("{} Bits/Channel", depth.bits()), edit, |merged| {
        crate::adjust_params::with_warnings(Value::Null, merged.into_iter().collect())
    })
}

enum DepthTone {
    None,
    DefaultTransfer(photocraft_compose::adjust::Transfer),
    DecodeCurve(craft_cms::Curve),
    /// Narrowing: encode linear light through the inverse of this tone curve.
    EncodeCurve(craft_cms::Curve),
    Transform(Box<craft_cms::Transform>),
}

/// A profile's linear variant named as the reference application names it.
fn named_linear(mut p: craft_cms::Profile, description: String) -> craft_cms::Profile {
    p.description = description;
    p.with_encoded_bytes()
}

fn linear_srgb_bytes() -> std::sync::Arc<Vec<u8>> {
    let p = craft_cms::Builtin::LinearSrgb.profile().clone();
    named_linear(p, format!("{}{LINEAR_RGB_SUFFIX}", craft_cms::Builtin::Srgb.description())).to_bytes()
}

fn linear_gray_bytes() -> std::sync::Arc<Vec<u8>> {
    named_linear(craft_cms::builtin::linear_gray().clone(), "Linear Grayscale Profile".into()).to_bytes()
}

const LINEAR_RGB_SUFFIX: &str = " (Linear RGB Profile)";
/// Linear profile names written before #16585, which named the profile `<Profile> (Linear)`.
const LEGACY_LINEAR_SUFFIX: &str = " (Linear)";

/// The name of a linear profile's sRGB-encoded variant, without either linear suffix.
fn encoded_name(linear: &str) -> String {
    let base = linear.strip_suffix(LINEAR_RGB_SUFFIX).or_else(|| linear.strip_suffix(LEGACY_LINEAR_SUFFIX)).unwrap_or(linear);
    format!("{base} (sRGB-encoded)")
}

/// Plans the tone-curve operation and resulting ICC profile when `doc` crosses 32-bit float
/// depth, so exports and canvas display agree with the stored samples (#16562).
fn plan_depth_crossing(doc: &Document, current: SampleType, depth: SampleType, working: &craft_cms::Profile) -> (DepthTone, Option<std::sync::Arc<Vec<u8>>>) {
    use craft_cms::{Builtin, ColorSpace, Curve, Intent, Profile, Transform};

    let crosses = (current == SampleType::F32) != (depth == SampleType::F32) && matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale);
    if !crosses {
        return (DepthTone::None, None);
    }
    let to_linear = depth == SampleType::F32;
    let default_transfer = photocraft_compose::adjust::Transfer::for_document(doc.mode, if to_linear { current } else { depth });
    match doc.mode {
        ColorMode::Rgb => {
            let own = doc.icc_profile.as_ref().and_then(|b| Profile::parse(b).ok()).filter(|p| p.color_space == ColorSpace::Rgb);
            let is_linear = |p: &Profile| p.is_matrix_shaper() && p.trc.as_ref().is_some_and(|t| t.iter().all(Curve::is_identity));
            if to_linear {
                match own {
                    Some(ref p) if is_linear(p) => (DepthTone::None, None),
                    None => (DepthTone::DefaultTransfer(default_transfer), Some(linear_srgb_bytes())),
                    Some(ref p) if p.same_colors(Builtin::Srgb.profile()) => (DepthTone::DefaultTransfer(default_transfer), Some(linear_srgb_bytes())),
                    Some(ref p) if p.is_matrix_shaper() => {
                        let mut q = p.clone();
                        q.trc = Some([Curve::Identity, Curve::Identity, Curve::Identity]);
                        let q = named_linear(q, format!("{}{LINEAR_RGB_SUFFIX}", p.description));
                        let tone = match &p.trc {
                            Some([r, g, b]) if r == g && g == b => DepthTone::DecodeCurve(r.clone()),
                            _ => Transform::new(p, &q, Intent::RelativeColorimetric, false)
                                .map(|t| DepthTone::Transform(Box::new(t)))
                                .unwrap_or(DepthTone::DefaultTransfer(default_transfer)),
                        };
                        (tone, Some(q.to_bytes()))
                    }
                    Some(ref p) => {
                        let dst = Builtin::LinearSrgb.profile();
                        let tone = Transform::new(p, dst, Intent::RelativeColorimetric, false)
                            .map(|t| DepthTone::Transform(Box::new(t)))
                            .unwrap_or(DepthTone::DefaultTransfer(default_transfer));
                        (tone, Some(dst.to_bytes()))
                    }
                }
            } else {
                match own {
                    None => (DepthTone::DefaultTransfer(default_transfer), None),
                    Some(ref p) if p.same_colors(Builtin::LinearSrgb.profile()) => {
                        (DepthTone::DefaultTransfer(default_transfer), Some(Builtin::Srgb.profile().to_bytes()))
                    }
                    Some(ref p) if is_linear(p) => {
                        let c = craft_cms::curve::srgb_trc();
                        let mut q = p.clone();
                        q.trc = Some([c.clone(), c.clone(), c]);
                        if q.same_colors(Builtin::DisplayP3.profile()) {
                            (DepthTone::DefaultTransfer(default_transfer), Some(Builtin::DisplayP3.profile().to_bytes()))
                        } else {
                            // Any other linear RGB document is converted to the working RGB.
                            match Transform::new(p, working, Intent::RelativeColorimetric, false) {
                                Ok(t) => (DepthTone::Transform(Box::new(t)), Some(working.to_bytes())),
                                Err(_) => {
                                    q.description = encoded_name(&p.description);
                                    (DepthTone::DefaultTransfer(default_transfer), Some(q.with_encoded_bytes().to_bytes()))
                                }
                            }
                        }
                    }
                    // 32-bit float documents always hold linear light (including older files tagged
                    // with an encoded profile), so narrow through the transfer curve while keeping
                    // the existing encoded profile.
                    Some(_) => (DepthTone::DefaultTransfer(default_transfer), None),
                }
            }
        }
        ColorMode::Grayscale => {
            let own = doc.icc_profile.as_ref().and_then(|b| Profile::parse(b).ok()).filter(|p| p.color_space == ColorSpace::Gray);
            let is_linear = |p: &Profile| p.same_colors(craft_cms::builtin::linear_gray()) || p.gray_trc.as_ref().is_some_and(Curve::is_identity);
            if to_linear {
                match own {
                    Some(ref p) if is_linear(p) => (DepthTone::None, None),
                    Some(ref p) => {
                        let tone = match &p.gray_trc {
                            Some(c) => DepthTone::DecodeCurve(c.clone()),
                            None => DepthTone::DefaultTransfer(default_transfer),
                        };
                        (tone, Some(linear_gray_bytes()))
                    }
                    None => (DepthTone::DefaultTransfer(default_transfer), Some(linear_gray_bytes())),
                }
            } else {
                match own {
                    None => (DepthTone::DefaultTransfer(default_transfer), None),
                    Some(ref p) if is_linear(p) => {
                        // The working gray, whatever Color Settings holds: the samples are encoded
                        // through its curve so 128 comes back as 128.
                        match &working.gray_trc {
                            Some(c) if !working.same_colors(Builtin::DotGain20Compat.profile()) => {
                                (DepthTone::EncodeCurve(c.clone()), Some(working.to_bytes()))
                            }
                            Some(_) => (DepthTone::DefaultTransfer(default_transfer), Some(working.to_bytes())),
                            // A lookup-table working gray has no curve to encode through: the samples take the
                            // default transfer (gamma 1.732), so the tag is the profile with that curve, which
                            // describes them, not the working gray.
                            None => (DepthTone::DefaultTransfer(default_transfer), Some(Builtin::DotGain20Compat.profile().to_bytes())),
                        }
                    }
                    Some(_) => (DepthTone::DefaultTransfer(default_transfer), None),
                }
            }
        }
        _ => (DepthTone::None, None),
    }
}

/// The transform for model colours of a linear RGB document `icc` going to `working`. Colour
/// values stay in the document's encoded space at every depth (widening leaves them alone),
/// so they leave through the profile's encoded variant, not the linear one the samples use: a
/// built-in's own curve when the colorants are its (ProPhoto's gamma 1.8), else the sRGB curve.
fn encoded_colour_transform(icc: Option<&[u8]>, working: &craft_cms::Profile) -> Option<craft_cms::Transform> {
    craft_cms::Transform::new(&encoded_colour_profile(icc)?, working, craft_cms::Intent::RelativeColorimetric, false).ok()
}

/// The profile the model colours of a linear RGB document `icc` are in: its encoded variant
/// ([`encoded_colour_transform`]). `None` for no profile, or one that is not RGB.
pub(crate) fn encoded_colour_profile(icc: Option<&[u8]>) -> Option<craft_cms::Profile> {
    use craft_cms::{Builtin, ColorSpace, Curve, Profile};
    let linear = Profile::parse(icc?).ok().filter(|p| p.color_space == ColorSpace::Rgb)?;
    let identity = |p: &Profile| p.trc.as_ref().is_some_and(|t| t.iter().all(Curve::is_identity));
    let known = Builtin::ALL.into_iter().map(Builtin::profile).filter(|b| b.color_space == ColorSpace::Rgb && b.is_matrix_shaper() && !identity(b)).find(|b| {
        let mut l = (*b).clone();
        l.trc = Some([Curve::Identity, Curve::Identity, Curve::Identity]);
        l.same_colors(&linear)
    });
    Some(known.cloned().unwrap_or_else(|| {
        let c = craft_cms::curve::srgb_trc();
        let mut q = linear.clone();
        q.trc = Some([c.clone(), c.clone(), c]);
        q
    }))
}

/// Fill, text, shape and effect colours of a linear gray document narrowing to `target`: they
/// stay in the gray the document had before widening and are read through `target` after the
/// retag, so they convert like the pixels. Widening kept that gray; without it (a reopened
/// file) the default transfer's Dot Gain 20% stands in.
fn convert_gray_model_colours(doc: &mut Document, target: &craft_cms::Profile) {
    let own = match (&doc.gray_before_linear, &doc.icc_profile) {
        (Some(before), Some(icc)) if before.linear == *icc => {
            craft_cms::Profile::parse(&before.own).ok().filter(|p| p.color_space == craft_cms::ColorSpace::Gray)
        }
        _ => None,
    };
    let source = own.as_ref().unwrap_or_else(|| craft_cms::Builtin::DotGain20Compat.profile());
    if let Ok(ct) = craft_cms::Transform::new(source, target, craft_cms::Intent::RelativeColorimetric, false) {
        let mode = doc.mode;
        crate::color_cmds::convert_model_colors(doc, mode, mode, &ct);
    }
}

pub(crate) fn change_depth(doc: &mut Document, depth: SampleType) {
    let working = crate::color_cmds::working_profile(doc.mode);
    change_depth_with(doc, depth, &working);
}

/// [`change_depth`] with the working profile Color Settings holds for the document's mode.
fn change_depth_with(doc: &mut Document, depth: SampleType, working: &craft_cms::Profile) {
    let current = doc.depth;
    // 32-bit documents hold linear light (as Photoshop's do: grey 128 becomes 0.2159, measured
    // in Photoshop 27.11), so the colour samples cross the document's tone curve when the
    // depth crosses 32 bits: decoded after widening, encoded before narrowing (so no linear
    // value is quantised to 8 or 16 bits). Masks, alpha and channels are not colour.
    let to_linear = depth == SampleType::F32;
    let doc_mode = doc.mode;
    let (tone, next_icc) = plan_depth_crossing(doc, current, depth, working);
    if !to_linear {
        match &tone {
            DepthTone::DefaultTransfer(transfer) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| surf.map_color(|v| transfer.encode(v).clamp(0.0, 1.0)));
                // A linear gray document narrowing to a tagged gray: its model colours convert
                // like the pixels, as in the encode-curve case below.
                if doc_mode == ColorMode::Grayscale
                    && current == SampleType::F32
                    && let Some(target) = next_icc.as_deref().and_then(|b| craft_cms::Profile::parse(b).ok())
                {
                    convert_gray_model_colours(doc, &target);
                }
            }
            DepthTone::EncodeCurve(curve) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| surf.map_color(|v| curve.eval_inverse(v.max(0.0)).clamp(0.0, 1.0)));
                convert_gray_model_colours(doc, working);
            }
            DepthTone::Transform(t) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| {
                    let fmt = surf.format();
                    *surf = crate::color_cmds::convert_surface(surf, doc_mode, fmt, t);
                });
                // Fill, text, shape and effect colours are retagged with the pixels, so they
                // convert too (no cache to rebuild them from).
                if let Some(ct) = encoded_colour_transform(doc.icc_profile.as_deref().map(Vec::as_slice), working) {
                    crate::color_cmds::convert_model_colors(doc, doc_mode, doc_mode, &ct);
                }
            }
            DepthTone::None | DepthTone::DecodeCurve(_) => {}
        }
    }
    convert_layers_depth(&mut doc.layers, depth);
    if to_linear {
        match tone {
            DepthTone::None => {}
            DepthTone::DefaultTransfer(transfer) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| surf.map_color(|v| transfer.decode(v)));
            }
            DepthTone::DecodeCurve(curve) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| surf.map_color(|v| curve.eval64(f64::from(v.max(0.0))) as f32));
            }
            DepthTone::EncodeCurve(_) => {}
            DepthTone::Transform(t) => {
                for_each_surface(&mut doc.layers, false, &mut |surf, _| {
                    let fmt = surf.format();
                    *surf = crate::color_cmds::convert_surface(surf, doc_mode, fmt, &t);
                });
            }
        }
    }
    for ch in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        let f = ch.surface.format().with_sample(depth);
        ch.surface = ch.surface.convert(f);
    }
    if current != SampleType::F32 && to_linear {
        // Widening a gray document: remember the gray its model colours are in.
        // An untagged one was decoded through the default transfer, so the Dot Gain 20% that
        // narrowing reads it with then stands in (`convert_gray_model_colours`): with it, a later
        // conversion to RGB reads the colours in it too (#29778).
        doc.gray_before_linear = match (&next_icc, &doc.icc_profile) {
            (Some(linear), own) if doc_mode == ColorMode::Grayscale => Some(photocraft_doc::GrayBeforeLinear {
                linear: linear.clone(),
                own: own.clone().unwrap_or_else(|| craft_cms::Builtin::DotGain20Compat.profile().to_bytes()),
            }),
            _ => None,
        };
    } else if current == SampleType::F32 && !to_linear {
        doc.gray_before_linear = None;
    }
    if let Some(icc) = next_icc {
        doc.icc_profile = Some(icc);
    }
    doc.depth = depth;
    crate::adjust_params::fit_light_layers(doc);
}

/// The id of the source a smart object's own placed-layer data (`SoLd`, or a CS2 `PlLd` record) names.
fn placed_id(raw: &[u8]) -> Option<String> {
    match photocraft_io::smart_map::parse_sold(raw) {
        Some(placed) => Some(placed.idnt),
        None => photocraft_io::blocks::parse_plld(raw).map(|(id, _)| id),
    }
}

/// Points the linked smart objects of `doc`, a copy without a file of its own, straight at their files: a link stored
/// relative to `original`, the path of the document `doc` was copied from, has no folder to start from in the copy
/// (#32581). A path that is not followed stays as it is, as do the ids of files a PSD holds in its linked-layer
/// blocks and the id a layer's own placed-layer data names, which a PSD with no record of the file (a missing source,
/// or a cut-short block) still links by.
fn follow_links_from(doc: &mut Document, original: Option<&str>) {
    let Some(original) = original.map(std::path::Path::new) else { return };
    let items = photocraft_io::linked::item_uuids(&doc.metadata);
    let stamps = &mut doc.metadata.linked_stamps;
    // What the layers last read of each file, by the path they link it by in the copy, so a file changed since still
    // shows as out of date. Only links a layer uses count: a path no layer links any more can still have a record.
    let mut read = BTreeMap::<String, Option<Stamp>>::new();
    for_each_layer(&mut doc.layers, &mut |l| {
        let LayerContent::Smart(sm) = &mut l.content else { return };
        let SmartSource::Linked { path } = &mut sm.source else { return };
        if items.contains(path) || sm.psd_raw.as_deref().is_some_and(|raw| placed_id(raw).as_deref() == Some(path.as_str())) {
            return;
        }
        let stamp = stamps.get(path).copied();
        // Relative: it resolves, but only from a document's folder.
        if crate::doc_path::resolve_in(path, None) == Err(NotFollowed::NoDocumentFolder) {
            let Ok(file) = crate::doc_path::resolve_in(path, Some(original)) else { return };
            let Some(file) = file.to_str() else { return };
            *path = file.to_string();
        }
        let kept = read.entry(path.clone()).or_default();
        *kept = match (*kept, stamp) {
            // Links that read different versions: whatever version were kept, the file could later come to match it
            // (before the copy is added, or after a save and reopen) and hide that another layer reads other pixels.
            (Some(a), Some(b)) if a != b => Some(MIXED_VERSIONS),
            (a, b) => a.or(b),
        };
    });
    for (path, stamp) in read {
        match stamp {
            Some(stamp) => stamps.insert(path, stamp),
            None => stamps.remove(&path),
        };
    }
}

/// Image → Duplicate.
fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // An automation session names a document by its path inside the session's folders: a relative one does not
    // start at the working directory, so links are not resolved from it.
    let original = d.path.clone().filter(|path| s.authorize.is_none() || std::path::Path::new(path).is_absolute());
    let mut doc = (*d.doc).clone();
    // As Photoshop: the copy starts without a selection (the source keeps its own); alpha
    // channels, guides and paths are copied.
    doc.selection = None;
    doc.id = photocraft_doc::DocId::fresh();
    let untitled = || crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n));
    // An empty name is named like a new document, as File > New does.
    doc.name = match p.get("name").and_then(Value::as_str) {
        Some("") => untitled(),
        Some(name) => name.to_string(),
        None => format!("{} copy", d.doc.name),
    };
    if p.get("mergedOnly").and_then(Value::as_bool).unwrap_or(false) {
        let buf = flatten_whole(&doc, "image.duplicate")?;
        let fmt = doc.pixel_format();
        let mut surf = Surface::new(fmt);
        let vals: Vec<f32> = buf.px.iter().flat_map(|q| photocraft_raster::from_rgba(&fmt, *q)).collect();
        surf.write_region(doc.bounds(), &vals);
        surf.prune();
        // As Photoshop: a source with a Background gives one (opaque, locked); otherwise a plain
        // "Layer 1" that keeps the composite's transparency.
        let has_background = doc.background().is_some();
        let mut merged = Layer::new(if has_background { "Background" } else { "Layer 1" }, LayerContent::Raster(surf));
        merged.locks.transparency = has_background;
        merged.locks.position = has_background;
        doc.layers = vec![merged].into();
        // The copy has no artboards, so none of their shift either (#31362).
        doc.artboard_origin = [0, 0];
        // A merged-only copy has no original layers for saved comps to restore.
        // Don't carry dangling comp state into a single-layer flattened document.
        doc.layer_comps.clear();
        doc.last_applied_comp = None;
        doc.layout_comp = None;
        doc.last_document_state = None;
        // Likewise, variables drove template layers that no longer exist: drop the whole
        // binding set (defs, data sets and the active index) on the flattened copy.
        doc.variables = photocraft_doc::Variables::default();
    }
    reidentify_copied_layers(&mut doc);
    follow_links_from(&mut doc, original.as_deref());
    let name = doc.name.clone();
    let index = s.add_document(doc, None);
    if let Some(st) = s.active_mut() {
        st.history.set_current_label("Duplicate Image");
        // The copy has never been saved; closing it must ask before discarding its content.
        st.saved_revision = 0;
    }
    Ok(json!({ "document": index, "name": name }))
}

/// `image.duplicate` with the History Brush source its copy starts on (#12845). `add_document` took
/// an open snapshot holding the document the copy was made from, so the open-snapshot default names
/// that row; the copy's own baseline is the "Duplicate Image" state, so that state is its source.
/// The copy, full or merged, also keeps the source's Color Sampler points, which lie beside the
/// document in [`crate::DocState`].
/// A wrapper, so the pin stays out of `duplicate`: main's #14680 fix ends that function, and a line
/// inside it would conflict when main is merged in.
pub(crate) fn duplicate_with_source(s: &mut Session, p: &Value) -> Result<Value> {
    let samplers = s.active().map(|d| d.color_samplers.clone()).unwrap_or_default();
    let slices_locked = s.slices_locked();
    let out = duplicate(s, p)?;
    // Whether the copy takes over Lock Slices was not measured: it stays locked, as before (#30832).
    if slices_locked && let Some(copy) = s.active().map(|d| d.doc.id) {
        s.file_menu.slices_locked.push(copy);
    }
    if let Some(st) = s.active_mut() {
        st.source_state_id = st.history.row_id(0);
        st.color_samplers = samplers;
    }
    Ok(out)
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

/// Image menu command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "image.imageSize",
            "Image Size…",
            ["Image"],
            r##"{"width":number,"height":number,"units":"px|pt"="px" (points use the document's current resolution),"percent":%? (both sides; an explicit side wins),"resolution":ppi,"keepPrintSize":bool=false (with only a resolution: resample the pixels to keep the print size),"scaleStyles":bool=true (scale layer effects with the pixels),"noise":0..100=0 (integer; Reduce Noise, explicit Preserve Details enlargement only),"resample":"automatic|preserveDetails|bicubicSmoother|bicubicSharper|bicubicAutomatic|bicubic|nearest|bilinear|lanczos|none"="bicubic"} → {width,height} (the document's size after the command; "none" changes the resolution only)"##,
            has_doc,
            image_size
        ),
        spec!(
            "image.canvasSize",
            "Canvas Size…",
            ["Image"],
            r##"{"width":number,"height":number,"units":"px|percent"="px" (percent uses each current side; relative percent adds that share, so -50 halves a side),"relative":bool=false,"anchor":"topLeft|top|topRight|left|center|right|bottomLeft|bottom|bottomRight"="center","extensionColor":"background|foreground|white|black|gray|transparent|#rrggbb"="background"}"##,
            has_doc,
            canvas_size
        ),
        spec!(
            "image.crop",
            "Crop",
            ["Image"],
            r##"{"x":px,"y":px,"width":px,"height":px,"angle":-3600..3600=0,"deleteCroppedPixels":bool=true,"contentAware":bool=false,"targetWidth":px,"targetHeight":px,"resolution":ppi,"resample":"bicubic|bilinear|nearest|lanczos|preserveDetails"="bicubic"} → {x,y,width,height,documentWidth,documentHeight,resolution} (x/y/width/height, all four or none: without them the selection's bounds are cropped to; targetWidth/targetHeight, both or neither: the cropped area is resampled to exactly that size, as Image Size, in the same undo step; resolution: the document's new ppi; deleteCroppedPixels false: the pixels past the frame are kept and the Background becomes a normal layer, "Layer 0", so an extension is transparent on every layer that contentAware doesn't fill; contentAware: the Crop tool's Fill › Content-Aware Fill uses surrounding pixels to fill areas uncovered by a rotated or extending crop. With a visible, unlocked pixel layer at full opacity and fill opacity, blend mode Normal, without a layer or vector mask, not clipped, with default Blend If and no channel excluded from blending, without layer effects, with default advanced blending options, outside any frame or artboard (all of this holding for the groups around it too, whose blend mode may also be Pass Through), with non-transparent pixels of the original canvas inside the frame to sample, active above a Background, only that layer is filled, from its own pixels, and the Background takes the background colour (with deleteCroppedPixels false, Layer 0 stays transparent there). If that layer has a lower opacity, another blend mode, a mask, a clipping mask, Blend If ranges, excluded channels, layer effects or other advanced blending options, or is in such a group, a frame or an artboard, both it and the Background are filled. Without a Background, a visible, unlocked active pixel layer is filled from its own visible pixels, with deleteCroppedPixels on or off. Otherwise the fill targets the Background, also when it becomes Layer 0, or the active pixel layer if there is no Background. A fill that would add only transparency is left out: the step is then a plain "Crop".)"##,
            has_doc,
            crop
        ),
        spec!(
            "image.trim",
            "Trim…",
            ["Image"],
            r##"{"basedOn":"transparent|topLeft|bottomRight"="transparent","top":bool=true,"bottom":bool=true,"left":bool=true,"right":bool=true}"##,
            trim_enabled,
            trim
        ),
        spec!(
            "image.mode.rgb",
            "RGB Color",
            ["Image", "Mode"],
            r##"{"profile":"<builtin id>|working|/path/to/profile.icc"=working (Indexed→RGB preserves the document profile unless explicit),"intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true}"##,
            has_doc,
            |s, p| convert_mode(s, ColorMode::Rgb, p)
        ),
        spec!(
            "image.mode.grayscale",
            "Grayscale",
            ["Image", "Mode"],
            r##"{"profile":"<builtin id>|working|/path/to/profile.icc"=working,"intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true,"flatten":bool=false (flatten the layers before converting),"ratio":1..16=1 (Bitmap only: averages each ratio x ratio block into one pixel; a ratio that does not divide both the width and the height keeps the size)} (with one alpha or spot channel targeted in RGB, CMYK, Lab or Indexed, or one colour channel in RGB, CMYK or Lab, that channel becomes the flat grey picture, everything else is discarded and the reply names it in `extracted`; other targets, other modes and Quick Mask convert the picture, so target the composite first for that)"##,
            has_doc,
            |s, p| convert_mode(s, ColorMode::Grayscale, p)
        ),
        spec!(
            "image.mode.cmyk",
            "CMYK Color",
            ["Image", "Mode"],
            r##"{"profile":"<builtin id>|working|/path/to/profile.icc"=working,"intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true,"flatten":bool=false (flatten the layers before converting)}"##,
            has_doc,
            |s, p| convert_mode(s, ColorMode::Cmyk, p)
        ),
        spec!(
            "image.mode.lab",
            "Lab Color",
            ["Image", "Mode"],
            r##"{"profile":"<builtin id>|working|/path/to/profile.icc"=working,"intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true,"flatten":bool=false (flatten the layers before converting)}"##,
            has_doc,
            |s, p| convert_mode(s, ColorMode::Lab, p)
        ),
        spec!("image.mode.bits8", "8 Bits/Channel", ["Image", "Mode"], "{}", has_doc, |s, p| convert_depth(s, SampleType::U8, p)),
        spec!("image.mode.bits16", "16 Bits/Channel", ["Image", "Mode"], "{}", bit_depth_enabled, |s, p| convert_depth(s, SampleType::U16, p)),
        spec!(
            "image.mode.bits32",
            "32 Bits/Channel",
            ["Image", "Mode"],
            r##"{"flatten":bool (RGB 8-bit documents with an adjustment layer this depth cannot keep: Vibrance, Clarity and dehaze, Invert, Posterize, Threshold or Gradient Map; true flattens the image first; false discards such layers and keeps the others; without it a visible one is merged with the layers below it, as is a Vibrance layer in a group unless true)}"##,
            bits32_enabled,
            |s, p| convert_depth(s, SampleType::F32, p)
        ),
        spec!("image.duplicate", "Duplicate…", ["Image"], r##"{"name":text,"mergedOnly":bool=false}"##, has_doc, duplicate_with_source),
    ]
}

#[cfg(test)]
#[path = "image_cmds/duplicate_linked_files_tests.rs"]
mod duplicate_linked_files_tests;

#[cfg(test)]
#[path = "image_cmds/duplicate_selection_tests.rs"]
mod duplicate_selection_tests;

#[cfg(test)]
#[path = "image_mode_bits32_cmyk_lab_tests.rs"]
mod image_mode_bits32_cmyk_lab_tests;
#[cfg(test)]
#[path = "mode_indexed_bit_depth_tests.rs"]
mod mode_indexed_bit_depth_tests;

#[cfg(test)]
#[path = "mode_change_vibrance_layer_tests.rs"]
mod mode_change_vibrance_layer_tests;

#[cfg(test)]
#[path = "mode_32bit_discard_keeps_layers_tests.rs"]
mod mode_32bit_discard_keeps_layers_tests;

#[cfg(test)]
#[path = "mode_discarded_adjustment_kinds_tests.rs"]
mod mode_discarded_adjustment_kinds_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod canvas_size_relative_percent_tests;

#[cfg(test)]
mod canvas_size_selection_tests;

#[cfg(test)]
mod trim_background_tests;

#[cfg(test)]
#[path = "image_cmds/duplicate_history_tests.rs"]
mod duplicate_history_tests;

#[cfg(test)]
#[path = "image_size_drops_selection_tests.rs"]
mod image_size_drops_selection_tests;

#[cfg(test)]
#[path = "image_size_reduce_noise_tests.rs"]
mod image_size_reduce_noise_tests;

#[cfg(test)]
mod canvas_size_noop_history_tests;

#[cfg(test)]
#[path = "image_cmds/trim_noop_tests.rs"]
mod trim_noop_tests;

#[cfg(test)]
mod canvas_size_gray_tests;

#[cfg(test)]
#[path = "crop_delete_forced_modes_tests.rs"]
mod crop_delete_forced_modes_tests;

#[cfg(test)]
#[path = "crop_bitmap_fill_tests.rs"]
mod crop_bitmap_fill_tests;

#[cfg(test)]
#[path = "crop_multichannel_fill_tests.rs"]
mod crop_multichannel_fill_tests;

#[cfg(test)]
#[path = "crop_indexed_palette_tests.rs"]
mod crop_indexed_palette_tests;

#[cfg(test)]
#[path = "crop_bitmap_turn_tests.rs"]
mod crop_bitmap_turn_tests;

#[cfg(test)]
#[path = "crop_imported_shape_cache_tests.rs"]
mod crop_imported_shape_cache_tests;

#[cfg(test)]
#[path = "image_size_layer_edge_tests.rs"]
mod image_size_layer_edge_tests;

#[cfg(test)]
mod trim_bitmap_tests;

#[cfg(test)]
#[path = "image_crop_keeps_selection_tests.rs"]
mod image_crop_keeps_selection_tests;

#[cfg(test)]
#[path = "image_cmds/trim_banded_tests.rs"]
mod trim_banded_tests;
