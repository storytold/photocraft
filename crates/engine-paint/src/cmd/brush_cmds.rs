//! Brush engine commands: the Brush/Pencil/Mixer Brush/Color Replacement tools, brush presets and
//! the session brush (`tools.setBrush`). The UI's options bar and Brush Settings panel call these.
//!
//! Brushes are [`BrushSettings`] serialised as camelCase JSON; any command taking a `"brush"`
//! object deep-merges it onto the session brush, so partial objects work
//! (`{"scattering": {"enabled": true}}`). Strokes are deterministic: the jitter seed is the `seed`
//! param or a hash of the points, so a journaled command replays to identical pixels.

use std::ops::ControlFlow;

use crate::preset_store::PresetStoreExt;
use photocraft_compose::{Buffer, RenderBandsError};
use photocraft_doc::Document;
use photocraft_geom::Rect;
use photocraft_paint::mixer::MixerSettings;
use photocraft_paint::replace::{Limits, ReplaceMode, ReplaceSettings, Sampling, ToleranceControl, apply_color_replacement, color_replacement_effect};
use photocraft_paint::tile::PREVIEW_SIDE;
use photocraft_paint::{
    BrushPreset, BrushSettings, Pattern, PresetCaptures, PresetEraserMode, StoredTile, Stroke, StrokePoint, StrokeRenderer, TargetColor, TipShape,
    render_stroke_clipped,
};
// The sampled-tip tile type, which the tests build tips from.
#[cfg(test)]
use photocraft_paint::GrayTile;
use photocraft_raster::Surface;
use serde_json::{Value, json};

pub use crate::brush_defs::{MAX_DEFINED_TIP, MAX_TIP};
use crate::brush_defs::{sampled_brush, sampled_paint, validate_brush};
use crate::brush_preset_cmds::{addressed, occurrence_of, occurrence_param, preserve_selection};
use crate::channel_cmds::{InkTone, mask_rgb_gray, mask_rgb_gray_deep};
use crate::cmd::has_paintable;
use crate::commands::{CommandSpec, is_mask_target, paint_surface};
use crate::preset_store::forget_deleted_preset;
use crate::{DocState, EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}
fn num(p: &Value, k: &str) -> Option<f32> {
    p.get(k).and_then(Value::as_f64).map(|v| v as f32)
}
fn flag(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn color(v: Option<&Value>, d: [f32; 4]) -> [f32; 4] {
    match v {
        Some(Value::Array(a)) if a.len() >= 3 => {
            let c: Vec<f32> = a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
            [c[0], c[1], c[2], c.get(3).copied().unwrap_or(1.0)]
        }
        Some(Value::String(h)) => {
            let h = h.trim_start_matches('#');
            let c = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|v| f32::from(v) / 255.0);
            match (c(0), c(2), c(4)) {
                (Some(r), Some(g), Some(b)) if h.len() == 6 || h.len() == 8 => [r, g, b, c(6).unwrap_or(1.0)],
                _ => d,
            }
        }
        _ => d,
    }
}
fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// Largest stroke coordinate accepted (a few times the largest document side, 300 000 px).
pub(crate) const MAX_COORD: f64 = 1_000_000.0;

/// Parse `points`: arrays `[x, y, pressure?, tiltX?, tiltY?, rotation?, timeMs?, wheel?, pressurePresent?, rotationPresent?]` or
/// objects `{"x":…, "y":…, "pressure":…, "tiltX":…, …, "time":…}`.
/// Presence markers are 0/1 in arrays or booleans in objects; rotation also accepts -1 (array) or null (object) for unknown.
pub fn parse_points(p: &Value, cmd: &str) -> Result<Vec<StrokePoint>> {
    let arr = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(cmd, "missing `points`"))?;
    // Invalid pressure or provenance must not silently become a mouse sample or be discarded.
    if arr.iter().any(|v| match v {
        Value::Array(a) => {
            [2, 5].iter().any(|&i| a.get(i).is_some_and(|v| v.as_f64().is_none()))
                || a.get(8).is_some_and(|v| !matches!(v.as_f64(), Some(0.0 | 1.0)))
                || a.get(9).is_some_and(|v| !matches!(v.as_f64(), Some(-1.0 | 0.0 | 1.0)))
        }
        Value::Object(o) => {
            ["pressure", "rotation"].iter().any(|k| o.get(*k).is_some_and(|v| v.as_f64().is_none()))
                || o.get("pressurePresent").is_some_and(|v| v.as_bool().is_none())
                || o.get("rotationPresent").is_some_and(|v| !v.is_null() && v.as_bool().is_none())
        }
        _ => false,
    }) {
        return Err(bad(cmd, "point axes must be numeric; presence is 0/1 (array) or boolean (object), with rotation -1/null for unknown"));
    }
    let pts: Vec<StrokePoint> = arr
        .iter()
        .filter_map(|v| match v {
            Value::Array(a) => {
                let g = |i: usize| a.get(i).and_then(Value::as_f64);
                let mut sp = match g(2) {
                    Some(pressure) => StrokePoint::new(g(0)?, g(1)?, pressure as f32),
                    None => StrokePoint::without_pressure(g(0)?, g(1)?),
                };
                if let Some(present) = g(8) {
                    sp.pressure_present = present == 1.0;
                }
                sp.tilt_x = g(3).unwrap_or(0.0) as f32;
                sp.tilt_y = g(4).unwrap_or(0.0) as f32;
                sp.rotation = g(5).unwrap_or(0.0) as f32;
                // Legacy mouse arrays padded rotation with zero to reach pressurePresent.
                sp.rotation_present = match a.get(9) {
                    Some(_) if g(9) == Some(-1.0) => None,
                    Some(_) => g(9).map(|v| v == 1.0),
                    None => Some(g(5).is_some() && !(g(8) == Some(0.0) && sp.rotation == 0.0)),
                };
                sp.time = g(6).unwrap_or(0.0);
                sp.wheel = g(7).unwrap_or(1.0) as f32;
                Some(sp)
            }
            Value::Object(_) => serde_json::from_value(v.clone()).ok(),
            _ => None,
        })
        .collect();
    if pts.is_empty() {
        return Err(bad(cmd, "`points` is empty"));
    }
    check_coords(&pts, cmd)?;
    Ok(pts)
}

/// A stroke runs dab by dab along its length: an absurd coordinate would mean billions of dabs.
/// Shared by the painting and the retouch tools' `points` (#976).
pub(crate) fn check_coords(pts: &[StrokePoint], cmd: &str) -> Result<()> {
    if pts.iter().any(|q| !(q.x.abs() <= MAX_COORD && q.y.abs() <= MAX_COORD)) {
        return Err(bad(cmd, format!("point coordinates must be finite and within ±{MAX_COORD}")));
    }
    Ok(())
}

/// Where a stroke can change pixels: the box around the canvas and the layer's own bounds, which
/// reach past the canvas on a moved layer (#5067). Paint ends at its edge, as in the reference
/// application (#32204), so it takes the exact bounds: the tiles reach further than the pixels.
fn paintable_area(canvas: Rect, surf: &Surface) -> Rect {
    if canvas.contains_rect(&surf.tile_bounds()) {
        return canvas;
    }
    canvas.union(&surf.covered_bounds())
}

/// Deep-merge `patch` into `base` (objects merge key by key; anything else replaces).
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        // A different variant of an externally tagged enum (`{"tile":…}` → `{"procedural":…}`)
        // replaces the old one instead of merging into a two-variant object.
        (Value::Object(b), Value::Object(p)) if b.len() == 1 && p.len() == 1 && b.keys().next() != p.keys().next() => {
            *b = p.clone();
        }
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge(bv, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// Apply a JSON brush patch onto a brush.
pub fn merge_brush(base: &BrushSettings, patch: &Value, cmd: &str) -> Result<BrushSettings> {
    // Bitmaps the patch doesn't touch (sampled tips, pattern tiles: up to megabytes of base64) skip
    // the JSON round trip, so a Brush Settings slider on an imported tip stays cheap.
    let touches = |path: &[&str]| {
        let mut v = patch;
        for k in path {
            match v.get(k) {
                Some(x) => v = x,
                // A non-object on the way replaces the whole section.
                None => return !v.is_object(),
            }
        }
        true
    };
    let mut light = base.clone();
    let tip = (!touches(&["tip"])).then(|| std::mem::take(&mut light.tip));
    let dual_tip = (!touches(&["dualBrush", "tip"])).then(|| std::mem::take(&mut light.dual_brush.tip));
    let pattern = (!touches(&["texture", "pattern"])).then(|| std::mem::take(&mut light.texture.pattern));
    let mut v = serde_json::to_value(&light).map_err(|e| bad(cmd, e.to_string()))?;
    merge(&mut v, patch);
    // A legacy command sets both axes. The base JSON already has the new keys,
    // so copy the alias into axes the patch didn't set before deserialising it.
    if let Some(pose_patch) = patch.get("pose").and_then(Value::as_object)
        && let Some(legacy) = pose_patch.get("overrideTilt")
        && let Some(pose) = v.get_mut("pose").and_then(Value::as_object_mut)
    {
        for axis in ["overrideTiltX", "overrideTiltY"] {
            if !pose_patch.contains_key(axis) {
                pose.insert(axis.to_string(), legacy.clone());
            }
        }
    }
    let mut out: BrushSettings = serde_json::from_value(v).map_err(|e| bad(cmd, format!("invalid brush: {e}")))?;
    if let Some(t) = tip {
        out.tip = t;
    }
    out.drop_stale_tip_name(touches(&["tip"]) && !touches(&["tipName"]));
    if let Some(t) = dual_tip {
        out.dual_brush.tip = t;
    }
    if let Some(p) = pattern {
        out.texture.pattern = p;
    } else if !touches(&["texture", "patternId"]) {
        // The patch's own pattern is not the library's any more, which `load_brush_tips` would put in its place.
        out.texture.pattern_id = None;
    }
    if patch.get("size").is_some() && !touches(&["dualBrush", "size"]) {
        let new_size = out.size;
        out.size = base.size;
        out.resize_with_dual_brush(new_size);
    }
    Ok(out)
}

fn find_preset<'a>(s: &'a Session, name: &str, cmd: &str) -> Result<&'a BrushPreset> {
    photocraft_paint::presets::find(&s.tools.presets, name).ok_or_else(|| bad(cmd, format!("no brush preset named `{name}`")))
}

/// Does the tool painting `cmd` have Smoothing? The reference application gives these tools none:
/// they neither lag nor round the corners of a fast stroke (#2138), whatever the brush says.
pub(crate) fn has_smoothing(cmd: &str) -> bool {
    !matches!(cmd, "paint.cloneStamp" | "paint.healingBrush" | "paint.spotHealing" | "paint.colorReplacement" | "paint.backgroundEraser")
}

/// Resolve the brush for a stroke command: session brush ← `preset` ← `brush` ← legacy scalar
/// params; colours from the session; seed from `seed` or the points.
pub fn resolve_brush(s: &Session, p: &Value, cmd: &str) -> Result<BrushSettings> {
    let mut b = (*s.tools.brush).clone();
    if let Some(name) = p.get("preset").and_then(Value::as_str) {
        b = find_preset(s, name, cmd)?.picked_over(&s.tools.brush);
    }
    if let Some(patch) = p.get("brush").filter(|v| v.is_object()) {
        b = merge_brush(&b, patch, cmd)?;
    }
    // A library preset's tips stay on disk until a stroke uses them (#1843).
    s.load_brush_tips(&mut b).map_err(|e| bad(cmd, e))?;
    if let Some(v) = num(p, "size") {
        b.resize_with_dual_brush(v.max(0.5));
    }
    if let Some(v) = num(p, "hardness") {
        b.hardness = v.clamp(0.0, 1.0);
    }
    if let Some(v) = num(p, "opacity") {
        b.opacity = v.clamp(0.0, 1.0);
    }
    if let Some(v) = num(p, "flow") {
        b.flow = v.clamp(0.0, 1.0);
    }
    if let Some(v) = num(p, "spacing") {
        b.spacing = v.clamp(0.01, 10.0);
    }
    // `false` turns Smoothing off, rounded corners included (#2138); a number ticks it.
    if p.get("smoothing") == Some(&Value::Bool(false)) {
        b.smoothing.enabled = false;
    } else if let Some(v) = num(p, "smoothing") {
        b.smoothing.enabled = true;
        b.smoothing.amount = v.clamp(0.0, 1.0);
    }
    if !has_smoothing(cmd) {
        b.smoothing.enabled = false;
    }
    // Only the Brush and the Eraser were measured in a rotated view (#28481).
    if cmd == "paint.stroke" {
        b.view_angle = num(p, "viewAngle").filter(|v| v.is_finite()).unwrap_or(0.0) % 360.0;
    }
    b.color = color(p.get("color"), s.tools.foreground);
    let rgb = [b.color[0], b.color[1], b.color[2]];
    b.color_cmyk =
        if p.get("color").is_none_or(Value::is_null) { s.tools.picked_role_cmyk(0).map(|k| (rgb, k)) } else { s.tools.matching_cmyk(rgb).map(|k| (rgb, k)) };
    b.background = s.tools.background;
    b.erase = flag(p, "erase", false);
    b.seed = match p.get("seed").and_then(Value::as_u64) {
        Some(v) => v,
        None => photocraft_paint::rng::seed_from_bytes(p.get("points").map(|v| v.to_string()).unwrap_or_default().as_bytes()),
    };
    validate_brush(&b, cmd)?;
    Ok(b)
}

fn layer_id(s: &Session, p: &Value) -> Result<photocraft_doc::LayerId> {
    crate::commands::layer_param(s, p)
}

fn damage_json(s: &mut Session, dmg: Rect) -> Value {
    s.hint_damage(dmg);
    json!({ "damage": [dmg.x0, dmg.y0, dmg.width(), dmg.height()] })
}

/// The conversion into the grey level a Pencil stroke of `p` paints on an [`is_measured_mask_target`]: by the
/// RGB formula in an RGB document ([`mask_rgb_gray`] in 8 bit, else [`mask_rgb_gray_deep`]) and by colour
/// management ([`pencil_managed_mask_gray`]) in a CMYK, Lab or Grayscale one and on a Multichannel ink. A spot channel
/// takes the grey of [`ink_grey`](crate::channel_cmds::ink_grey).
/// `None`, the colour stays, on other targets, in other modes, in 32-bit CMYK, Lab and Multichannel, which were not
/// measured, and when the transform can't be built.
pub(crate) fn pencil_gray_on_target(s: &Session, p: &Value) -> Option<TargetColor> {
    use photocraft_color::{ColorMode, SampleType};
    let st = s.active().filter(|_| is_measured_mask_target(s, p))?;
    let spot = crate::channel_cmds::is_spot_target(&st.doc, p);
    match st.doc.mode {
        ColorMode::Rgb | ColorMode::Indexed if st.doc.depth == SampleType::U8 && (spot || st.doc.mode == ColorMode::Rgb) => {
            Some(TargetColor::new(mask_rgb_gray))
        }
        ColorMode::Rgb => Some(TargetColor::new(mask_rgb_gray_deep)),
        // A spot channel takes the working gray, not the document's own profile (#28467).
        ColorMode::Grayscale if spot => rgb_to_gray_profile(s, &crate::color_cmds::ColorExt::color(s).working(ColorMode::Grayscale)),
        ColorMode::Grayscale => pencil_managed_mask_gray(s, &st.doc),
        ColorMode::Cmyk | ColorMode::Lab if st.doc.depth != SampleType::F32 => pencil_managed_mask_gray(s, &st.doc),
        // Only an ink: a Quick Mask or alpha channel of a Multichannel document keeps its colour.
        ColorMode::Multichannel if st.doc.depth != SampleType::F32 && crate::channel_cmds::is_multichannel_ink(&st.doc, p) => {
            pencil_managed_mask_gray(s, &st.doc)
        }
        _ => None,
    }
}

/// The conversion into the grey level the Pencil writes onto a mask or channel of a non-RGB document (#28556),
/// at full precision: in the document's own gray profile in Grayscale and in the working gray space in CMYK, Lab
/// and Multichannel, which have none. 32-bit Grayscale stores it linear whatever the profile.
fn pencil_managed_mask_gray(s: &Session, doc: &photocraft_doc::Document) -> Option<TargetColor> {
    use crate::color_cmds::ColorExt;
    use photocraft_color::{ColorMode, SampleType};
    let dst = if doc.depth == SampleType::F32 {
        std::sync::Arc::new(craft_cms::builtin::linear_gray().clone())
    } else if doc.mode == ColorMode::Grayscale {
        s.color().document_profile(doc)
    } else {
        s.color().working(ColorMode::Grayscale)
    };
    rgb_to_gray_profile(s, &dst)
}

/// The conversion of a straight RGB colour in the RGB working space into the gray profile `dst` (relative
/// colorimetric, black point compensation), as equal R, G and B; `None` when the transform can't be built. A
/// colour it fails on stays as it is.
fn rgb_to_gray_profile(s: &Session, dst: &std::sync::Arc<craft_cms::Profile>) -> Option<TargetColor> {
    use crate::color_cmds::ColorExt;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let t = craft_cms::cached(&s.color().working(photocraft_color::ColorMode::Rgb), dst, opts).ok()?;
    Some(TargetColor::new(move |c| {
        let mut out = [0.0f32; 16];
        if t.eval(&[c[0], c[1], c[2]], &mut out).is_err() || !out[0].is_finite() {
            return c;
        }
        let g = out[0].clamp(0.0, 1.0);
        [g, g, g, c[3]]
    }))
}

/// The background colour Pencil Auto Erase paints on the target of `p` with `brush`: the same grey level as
/// the foreground gets there, so the stroke after a colour swap still finds it. With Color Dynamics
/// (`target_color`) it stays as picked, as the foreground does, and each dab takes the grey.
fn auto_erase_background_color(s: &Session, p: &Value, brush: &BrushSettings) -> Result<[f32; 4]> {
    let bg = s.tools.background;
    if brush.erase || brush.target_color.is_some() {
        return Ok(bg);
    }
    if let Some(gray) = pencil_gray_on_target(s, p) {
        return Ok(gray.apply(bg));
    }
    // One RGB component takes the level as a colour. In Lab and CMYK `component_level` converts either colour.
    let one = crate::color_channels::stroke_target(s, p)?.is_some_and(|colors| colors.len() == 1);
    let rgb = s.active().map(|st| &st.doc).filter(|doc| one && doc.mode == photocraft_color::ColorMode::Rgb && !flag(p, "block", false));
    Ok(rgb.map_or(bg, |doc| one_component_luma(doc).apply(bg)))
}

/// Whether `p` targets a mask or channel whose painted grey level was measured (#17637, #28555,
/// #28556, #28466): a non-group layer mask (pixel or adjustment layer), an alpha channel, Quick Mask, or a spot
/// channel or ink whose grey was measured (#28467). Smart filter masks and group masks were not.
fn is_measured_mask_target(s: &Session, p: &Value) -> bool {
    use crate::channel_cmds::{Target, target_of};
    let Some(st) = s.active() else { return false };
    match target_of(p) {
        Target::QuickMask => true,
        Target::Alpha(i) => st.doc.channels.get(i).is_some_and(|c| c.spot.is_none() || crate::channel_cmds::paints_ink_grey(&st.doc, p)),
        Target::Mask => layer_id(s, p).ok().and_then(|lid| st.doc.layer(lid)).is_some_and(|l| !matches!(l.content, photocraft_doc::LayerContent::Group(_))),
        Target::Pixels | Target::FilterMask => false,
    }
}

/// Whether `target` on `id` is a measured RGB 8- or 16-bit mask/channel target for the Eraser
/// (#17704, #28511): a layer or group mask, a smart filter mask, a Masked Areas alpha channel, or
/// Quick Mask. Selected Areas alpha channels, non-RGB or 32-bit documents, and a stroke a selection
/// limits (not measured) keep their existing conversion.
fn is_measured_rgb_mask_erase_target(s: &Session, target: crate::channel_cmds::Target, id: Option<photocraft_doc::LayerId>) -> bool {
    use crate::channel_cmds::Target;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::ColorIndicates;
    let Some(st) = s.active() else { return false };
    if st.doc.mode != ColorMode::Rgb || !matches!(st.doc.depth, SampleType::U8 | SampleType::U16) || st.doc.selection.is_some() {
        return false;
    }
    match target {
        Target::QuickMask => true,
        Target::Alpha(i) => st.doc.channels.get(i).is_some_and(|c| c.spot.is_none() && c.indicates != ColorIndicates::SelectedAreas),
        Target::Mask | Target::FilterMask => id.is_some_and(|lid| st.doc.layer(lid).is_some()),
        Target::Pixels => false,
    }
}

/// The level the Eraser writes on a layer, group or smart filter mask of an 8-bit Grayscale, Duotone, CMYK or Lab
/// document (#28505, #28511): the background colour's gray in the working gray space (RGB 0,200,0 writes 153 with Dot
/// Gain 20 %, 171 with Gray Gamma 2.2), not its luma. `None` for every other target and mode, which keep their
/// conversion, as do the cases that were not measured: other depths, Grayscale documents in Dot Gain 20 % or in another
/// profile than the working gray, and group and filter masks in a Duotone document or under a selection. Also `None` in
/// an automation session whose working space is a profile file, which it may not read.
fn non_rgb_mask_erase_gray(s: &Session, target: crate::channel_cmds::Target, id: Option<photocraft_doc::LayerId>) -> Option<[f32; 4]> {
    use crate::channel_cmds::Target;
    use crate::color_cmds::ColorExt;
    use photocraft_color::{ColorMode, SampleType};
    let doc = &s.active()?.doc;
    let group_or_filter = target == Target::FilterMask || matches!(doc.layer(id?)?.content, photocraft_doc::LayerContent::Group(_));
    if !matches!(target, Target::Mask | Target::FilterMask)
        || doc.depth != SampleType::U8
        || !matches!(doc.mode, ColorMode::Grayscale | ColorMode::Duotone | ColorMode::Cmyk | ColorMode::Lab)
        || (group_or_filter && (doc.mode == ColorMode::Duotone || doc.selection.is_some()))
        || (s.authorize.is_some() && [ColorMode::Rgb, ColorMode::Grayscale].into_iter().any(|mode| s.color().working_reads_file(None, mode)))
    {
        return None;
    }
    let working = s.color().working(ColorMode::Grayscale);
    if doc.mode == ColorMode::Grayscale {
        let hash = working.content_hash();
        if hash == craft_cms::Builtin::DotGain20Compat.profile().content_hash() || hash != s.color().document_profile(doc).content_hash() {
            return None;
        }
    }
    swatch_tone(s, &working, s.tools.background)
}

/// A swatch colour converted into the gray profile `dst` (relative colorimetric, black point compensation), as equal
/// R, G and B; `None` when the conversion fails.
fn swatch_tone(s: &Session, dst: &std::sync::Arc<craft_cms::Profile>, c: [f32; 4]) -> Option<[f32; 4]> {
    use crate::color_cmds::ColorExt;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let t = craft_cms::cached(&s.color().working(photocraft_color::ColorMode::Rgb), dst, opts).ok()?;
    let mut out = [0.0f32; 16];
    t.eval(&[c[0], c[1], c[2]], &mut out).ok()?;
    let g = out[0].is_finite().then(|| out[0].clamp(0.0, 1.0))?;
    Some([g, g, g, c[3]])
}

/// The target layer (`None` for a channel), brush and zoom of a stroke. On a mask or channel the
/// eraser paints the background colour (Photoshop).
fn stroke_target(s: &Session, p: &Value, brush: BrushSettings, ink_erase: bool) -> Result<(Option<photocraft_doc::LayerId>, BrushSettings, f32)> {
    use crate::channel_cmds::{Target, target_of};

    let target = target_of(p);
    // An Eraser stroke on a Multichannel document's inks has no layer to name: an imported one has none.
    let channel = matches!(target, Target::Alpha(_) | Target::QuickMask);
    let colors = crate::color_channels::stroke_target(s, p)?;
    let gray = is_mask_target(p) || channel || colors.is_some();
    let id = if channel || ink_erase { None } else { Some(layer_id(s, p)?) };
    let is_eraser = brush.erase && !clear_mode(p);
    let mut brush = if gray && brush.erase { target.erase_with_background(s, brush) } else { brush };
    if gray && is_eraser && is_measured_rgb_mask_erase_target(s, target, id) {
        brush.color = mask_rgb_gray(brush.color);
    }
    // On an ink the background is the grey the Brush paints there (#28466).
    if is_eraser
        && s.active().is_some_and(|st| crate::channel_cmds::is_spot_target(&st.doc, p))
        && let Some(gray) = pencil_gray_on_target(s, p)
    {
        // From the colour as picked: a Grayscale document's swatch grey is another conversion (#28467).
        brush.color = gray.apply(s.tools.background);
    }
    if is_eraser && let Some(gray) = non_rgb_mask_erase_gray(s, target, id) {
        brush.color = gray;
    }
    // Only the measured single RGB8 component takes the Eraser background's flat mask gray (#17705).
    // Channel writeback still restores the unselected samples and original transparency.
    if is_eraser
        && target == Target::Pixels
        && colors.is_some_and(|colors| colors.len() == 1)
        && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::U8)
    {
        brush.color = mask_rgb_gray(brush.color);
    }
    Ok((id, brush, num(p, "zoom").unwrap_or(1.0)))
}

/// The Eraser's background colour in a Bitmap document (#17702): pure black when its
/// Grayscale-document ink is 50 % or more, pure white otherwise.
fn bitmap_erase_bg(s: &Session, c: [f32; 4]) -> [f32; 4] {
    use crate::color_cmds::ColorExt;
    use photocraft_color::ColorMode;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let dot_gain_20 = s.color().settings.working_gray == craft_cms::Builtin::DotGain20Compat.id();
    let (dst, cutoff) =
        if dot_gain_20 { (std::sync::Arc::new(craft_cms::builtin::linear_gray().clone()), 0.30) } else { (s.color().working(ColorMode::Grayscale), 0.5) };
    let gray = craft_cms::cached(&s.color().working(ColorMode::Rgb), &dst, opts)
        .ok()
        .and_then(|t| {
            let mut out = [0.0f32; 16];
            (t.eval(&[c[0], c[1], c[2]], &mut out).is_ok() && out[0].is_finite()).then(|| out[0].clamp(0.0, 1.0))
        })
        .unwrap_or_else(|| bitmap_gray_fallback(c, dot_gain_20));
    let bw = if gray <= cutoff { 0.0 } else { 1.0 };
    [bw, bw, bw, c[3]]
}

/// The grey of `c` when the colour transform fails, in the space `bitmap_erase_bg` compares it in:
/// linear reflectance for the Dot Gain 20 % cutoff (each channel decoded before the weighted sum,
/// as the transform does), the encoded grey otherwise.
fn bitmap_gray_fallback(c: [f32; 4], linear: bool) -> f32 {
    use photocraft_color::convert::{rgb_to_gray, srgb_to_linear};
    let rgb = [c[0], c[1], c[2]];
    if linear { rgb_to_gray(rgb.map(srgb_to_linear)) } else { rgb_to_gray(rgb) }
}

fn bitmap_bw_table() -> photocraft_doc::ColorTable {
    photocraft_doc::ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None }
}

/// Whether this stroke is the Eraser painting pixels of a Bitmap document (#17703): it uses an
/// aliased tip (ignoring hardness) and a 50 % `opacity × selection` switch instead of blending.
fn is_bitmap_eraser(doc: &photocraft_doc::Document, p: &Value, brush: &BrushSettings) -> bool {
    doc.mode == photocraft_color::ColorMode::Bitmap && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && brush.erase && !clear_mode(p)
}

/// A single-point Eraser stroke (a click) below 50 % flow: #17703 did not measure whether flow
/// builds up past the switch in so short a stroke, so it keeps today's blended erase.
fn is_short_low_flow(brush: &BrushSettings, pts: &[StrokePoint]) -> bool {
    pts.len() == 1 && brush.flow < 0.5
}

/// The background colour a stroke on locked pixels paints: the Eraser's own conversion to the document, or
/// the shared one for the Clear mode of the Brush and Pencil.
fn stroke_background(s: &Session, p: &Value, brush: &BrushSettings, c: [f32; 4]) -> [f32; 4] {
    if brush.erase && !clear_mode(p) { crate::color_cmds::eraser_swatch_in_doc(s, c) } else { crate::color_cmds::swatch_in_doc(s, c) }
}

/// Erasing a layer with locked transparency (e.g. the Background) can't remove opacity, so it
/// paints the background colour instead (Photoshop).
fn erase_locked(brush: &mut BrushSettings, lock: bool, bg: [f32; 4], bg_inks: Option<[f32; 4]>) {
    if brush.erase && lock {
        brush.erase = false;
        brush.color = bg;
        brush.color_cmyk = bg_inks.map(|inks| ([bg[0], bg[1], bg[2]], inks));
    }
}

/// The Pencil paints the transparent pixels that a conversion to Indexed Color locks on `layer`
/// (#28573): the Index layer, which every palette with a transparent entry gives (#29076). That
/// conversion alone also sets the artboard lock of its Background. The Eraser, also in its Pencil
/// mode, and the Brush respect the lock, and so does the Pencil on a Background without the artboard
/// lock. `table` is the colour table when the target is layer pixels ([`paint_color_table`]).
fn paints_locked_index(
    cmd: &str,
    brush: &BrushSettings,
    doc: &Document,
    layer: Option<photocraft_doc::LayerId>,
    table: Option<&photocraft_doc::ColorTable>,
) -> bool {
    cmd == "paint.pencil"
        && !brush.erase
        && doc.mode == photocraft_color::ColorMode::Indexed
        && table.is_some_and(|t| t.transparent.is_some())
        && doc.background().is_some_and(|l| Some(l.id) == layer && l.locks.artboard)
}

/// The document's own CMYK profile (absent, built-in or not a CMYK document: `None`, the
/// default conversions), which the stroke's colour conversions must honour — the compositors
/// and composite exports enter the same scope.
pub(crate) fn doc_cmyk_space(s: &Session) -> Option<std::sync::Arc<photocraft_color::convert::CmykSpace>> {
    photocraft_color::convert::CmykSpace::for_profile(s.active().and_then(|d| d.doc.icc_profile.as_ref()))
}

/// [`stroke_with`] for another tool's stroke (the Adjustment Brush painting a mask): `brush`
/// resolved, no Auto Erase, history state `label`.
pub(super) fn stroke_into(s: &mut Session, cmd: &str, p: &Value, label: &str, brush: BrushSettings, pts: Vec<StrokePoint>) -> Result<Value> {
    stroke_with(s, cmd, p, label, brush, pts, false)
}

/// Stroke with a resolved brush onto the target layer (pixels or mask).
fn stroke_with(s: &mut Session, cmd: &str, p: &Value, label: &str, brush: BrushSettings, pts: Vec<StrokePoint>, auto_erase: bool) -> Result<Value> {
    let brush_clear = clear_mode(p);
    let raw_bg = s.tools.background;
    let auto_erase_bg = auto_erase_background_color(s, p, &brush)?;
    let auto_erase_colors = auto_erase_components(s, p)?;
    let bg_inks = s.tools.picked_role_cmyk(1);
    let bg_lab = if auto_erase { pencil_picked_lab(s, p, 1)? } else { None };
    let bg = stroke_background(s, p, &brush, raw_bg);
    let fg = brush.on_target(brush.color);
    let symmetry = s.active().and_then(|st| st.symmetry.clone());
    let ink_erase = ink_erase_grey(s, p, &brush, raw_bg)?;
    // A colour-component target (`{"color":i}`, `{"colors":[..]}`, or the Channels panel's selection) names the inks to erase.
    let ink_colors = if ink_erase.is_some() { crate::color_channels::stroke_target(s, p)? } else { None };
    let (id, brush, zoom) = stroke_target(s, p, brush, ink_erase.is_some())?;
    let cmyk = doc_cmyk_space(s);
    let mut auto_erase_background = None;
    // The live stroke the canvas already rendered for exactly these params: take its pixels
    // instead of rendering the whole stroke again (the hitch at pen-up).
    // The live preview always uses the Bitmap switch; a short low-flow click does not (see
    // `is_short_low_flow`), so it renders again instead of taking those pixels.
    let short_low_flow = is_short_low_flow(&brush, &pts);
    let live = s
        .live_commit
        .take()
        .filter(|l| l.matches(s, cmd, p, &pts))
        .filter(|_| !(short_low_flow && s.active().is_some_and(|st| is_bitmap_eraser(&st.doc, p, &brush))));
    let from_live = live.is_some();
    let is_bitmap_pixels = s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Bitmap)
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let bitmap_fg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, fg));
    let bitmap_bg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, bg));
    let bitmap_raw_bg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, raw_bg));
    let threshold = cmd == "paint.stroke" && threshold_mode(s, p).is_some();
    let bitmap_erase = brush.erase
        && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Bitmap)
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let erase_bg = if bitmap_erase { bitmap_erase_bg(s, raw_bg) } else { bg };
    let dmg = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        s.edit(label, |doc, _| {
            if let Some(grey) = ink_erase {
                return Ok(erase_inks(doc, &brush, grey, &pts, zoom, ink_colors));
            }
            if let Some(l) = live {
                let (surf, _) = crate::channel_cmds::target_surface(doc, id, p)?;
                *surf = l.surface;
                return Ok(l.bounds);
            }
            let sel = doc.selection.clone();
            let mut table = paint_color_table(doc, p);
            let bitmap_eraser = is_bitmap_eraser(doc, p, &brush) && !short_low_flow;
            let canvas = doc.bounds();
            let mode = doc.mode;
            let paints_locked = paints_locked_index(cmd, &brush, doc, id, table.as_ref());
            let ink = crate::channel_cmds::is_spot_target(doc, p);
            let (stored, lock) = crate::channel_cmds::target_surface(doc, id, p)?;
            let lock = lock && !paints_locked;
            let clip = paintable_area(canvas, stored);
            // An ink channel stores ink: the stroke goes over the tone of the tiles it covers (#28466).
            let mut tone = ink.then(|| InkTone::lazy(stored)).transpose()?;
            if let (Some(tone), true, Some(start)) = (&mut tone, auto_erase, pts.first()) {
                tone.reach([start_pixel(start)])?;
            }
            let mut brush = brush;
            if threshold {
                threshold_indexed_bitmap(&mut brush);
            }
            if let Some(c) = bitmap_fg {
                brush.color = c;
            }
            threshold_indexed_erase(mode, table.as_ref(), lock, &mut brush);
            if bitmap_eraser {
                brush.aliased = true;
            }
            if bitmap_erase && lock {
                table.get_or_insert_with(bitmap_bw_table);
            }
            erase_locked(&mut brush, lock, if bitmap_erase { erase_bg } else { bitmap_bg.unwrap_or(bg) }, bg_inks);
            if auto_erase {
                // A stroke in the table's colour starts on what the foreground painted as.
                let fg = bitmap_fg.unwrap_or_else(|| table.as_ref().map_or(fg, |t| table_color(t, fg)));
                // Not in #11940: Pencil Auto Erase keeps the plain background colour.
                auto_erase_background = Some(apply_auto_erase(
                    &mut brush,
                    (tone.as_ref().map_or(&*stored, |t| &t.painted), sel.is_some()),
                    pts.first(),
                    fg,
                    auto_erase_colors,
                    AutoEraseBackground { color: bitmap_raw_bg.unwrap_or(auto_erase_bg), inks: bg_inks, lab: bg_lab },
                    p.get("autoEraseBackground").and_then(Value::as_bool),
                ));
            }
            let format = stored.format();
            let render = |points: &[StrokePoint]| {
                let mut r = StrokeRenderer::new(&brush, Some(format), zoom)
                    .with_brush_clear(brush_clear)
                    .with_clip(clip)
                    .with_bitmap_threshold(bitmap_eraser && (symmetry.is_some() || !brush_clear));
                if symmetry.is_some() {
                    r = r.with_geometric_sampled_anchor();
                }
                r.push(points);
                r.finish();
                r
            };
            let reflected = symmetry.as_ref().map(|axis| axis.reflected_passes(&pts)).unwrap_or_default();
            let copies: Vec<_> = reflected.iter().filter(|p| crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(&pts, p)).map(|p| render(p)).collect();
            let mut original = render(&pts);
            if let Some(tone) = &mut tone {
                for pass in std::iter::once(&original).chain(&copies) {
                    tone.reach(pass.next_reach(true))?;
                }
            }
            let unpainted = stored.clone();
            let (pre, surf) = tone.as_mut().map_or((&unpainted, &mut *stored), InkTone::split);
            let damage = if copies.is_empty() {
                original.composite(pre, surf, sel.as_ref(), lock, true)
            } else {
                original.composite_union_many(&copies, pre, surf, sel.as_ref(), lock)
            };
            if let Some(table) = &table {
                keep_in_color_table(table, pre, surf, damage);
            }
            if let Some(tone) = &tone {
                tone.store(stored, damage)?;
            }
            Ok(damage)
        })
    })?;
    let mut r = damage_json(s, dmg);
    if from_live {
        r["fromLive"] = json!(true);
    }
    if let Some(background) = auto_erase_background {
        r["autoEraseBackground"] = json!(background);
    }
    Ok(r)
}

/// The grey an Eraser stroke writes into every ink channel of an 8-bit Multichannel document, whose
/// image lives in its channels with no pixels of its own (#17684), or `None` for any other stroke.
/// The reference writes the background colour's one grey in the working gray (RGB 0,200,0 gives 153 with
/// Dot Gain 20 % and 171 with Gray Gamma 2.2, #28467) into each ink, as Fill does. With Symmetry on it is refused (it would not be mirrored). Any other stroke on such a document is refused, with the same words as every
/// command that edits the image there; a stroke on one targeted channel is an ordinary channel stroke.
fn ink_erase_grey(s: &Session, p: &Value, brush: &BrushSettings, background: [f32; 4]) -> Result<Option<[f32; 4]>> {
    use crate::channel_cmds::{Target, target_of};
    let Some(st) = s.active() else { return Ok(None) };
    if target_of(p) != Target::Pixels || !st.doc.is_multichannel_inks_only() || st.doc.depth != photocraft_color::SampleType::U8 {
        return Ok(None);
    }
    if !brush.erase || clear_mode(p) {
        return Err(EngineError::Other("the image of a Multichannel document is in its channels; target a channel to edit it".into()));
    }
    // The ink path draws each dab once; it does not mirror them, so say so instead of ignoring the setting.
    if st.symmetry.is_some() {
        return Err(EngineError::Other("the Eraser can't paint with Symmetry in a Multichannel document; turn Symmetry off or target one channel".into()));
    }
    // Build-up deposits while the pointer is held, which needs a live stroke; the ink path has none and would drop the held time.
    if brush.build_up {
        return Err(EngineError::Other("the Eraser can't use Build-up in a Multichannel document; turn Build-up off or target one channel".into()));
    }
    Ok(Some(crate::channel_cmds::multichannel_grey(s, background)))
}

/// Whether `p` targets the first ink of a Multichannel document while all of them are targeted: the engine then runs
/// the stroke on every ink, and the live stroke shows them all (#27178).
fn paints_every_ink(s: &Session, p: &Value) -> bool {
    use crate::channel_cmds::{ChannelTarget, Target, is_multichannel_ink, target_of};
    let (Some(st), Target::Alpha(ink)) = (s.active(), target_of(p)) else { return false };
    st.channel_view.all_inks && st.channel_view.target == ChannelTarget::Alpha(ink) && is_multichannel_ink(&st.doc, p)
}

/// An Eraser stroke in a Multichannel document: `grey` (a tone) painted into every ink channel,
/// which stores density, blended per channel as the dab covers it. With a colour-component selection
/// only those inks change. Returns the damage.
fn erase_inks(
    doc: &mut photocraft_doc::Document,
    brush: &BrushSettings,
    grey: [f32; 4],
    pts: &[StrokePoint],
    zoom: f32,
    colors: Option<crate::color_channels::ColorChannels>,
) -> Rect {
    let sel = doc.selection.clone();
    let canvas = doc.bounds();
    let ink = 1.0 - grey[0];
    // The tone is a density, not a colour to vary: Color Dynamics would turn it into a hue.
    let brush = BrushSettings { erase: false, color: [ink, ink, ink, grey[3]], color_cmyk: None, color_dynamics: Default::default(), ..brush.clone() };
    let mut dmg = Rect::EMPTY;
    for (k, surf) in photocraft_engine_core::multichannel_cmds::inks_mut(doc).enumerate() {
        if colors.is_some_and(|c| !c.contains(k)) {
            continue;
        }
        let clip = paintable_area(canvas, surf);
        dmg = dmg.union(&render_stroke_clipped(surf, &brush, pts, sel.as_ref(), false, zoom, Some(clip)));
    }
    dmg
}

/// The background colour Pencil Auto Erase paints, with the inks and the Lab values it was picked as.
struct AutoEraseBackground {
    color: [f32; 4],
    inks: Option<[f32; 4]>,
    lab: Option<[f32; 3]>,
}

/// Pencil Auto Erase: a stroke that starts on a pixel of the foreground colour paints the
/// background colour instead (Photoshop). The match is exact (#11966): the foreground as the
/// layer would store it (its mode and depth) against the pixel, its alpha aside, so one level
/// off paints the foreground. In a CMYK layer a foreground picked as CMYK is probed as the inks
/// the stroke paints (#13060), not as its RGB stand-in converted back. In a Lab layer one picked
/// as Lab matches a pixel holding either the picked values, as the Pencil writes them (#28551), or
/// those of its RGB stand-in, as Fill and the Brush write it. An 8- or 16-bit Lab layer compares
/// 8-bit levels (#28550, #32220); in 16 bit only for the strokes #32220 measured, so one with a
/// selection (`selected`), in Behind or Clear mode, or started with a pen below full pressure keeps
/// the exact match. With one or two colour components targeted (`colors`) only those are
/// compared, as stored (#28558).
fn apply_auto_erase(
    brush: &mut BrushSettings,
    (surf, selected): (&Surface, bool),
    start: Option<&StrokePoint>,
    fg: [f32; 4],
    colors: Option<crate::color_channels::ColorChannels>,
    bg: AutoEraseBackground,
    background: Option<bool>,
) -> bool {
    let background = background.unwrap_or_else(|| start.is_some_and(|point| matches_auto_erase_foreground(brush, surf, selected, point, fg, colors)));
    if background {
        let rgb = [bg.color[0], bg.color[1], bg.color[2]];
        brush.color = bg.color;
        brush.color_cmyk = bg.inks.map(|inks| (rgb, inks));
        brush.color_lab = bg.lab.map(|lab| (rgb, lab));
    }
    background
}

/// The pixel a stroke that starts at `p0` tests for Auto Erase.
fn start_pixel(p0: &StrokePoint) -> Rect {
    let (x, y) = (p0.x.floor() as i32, p0.y.floor() as i32);
    Rect::new(x, y, x.saturating_add(1), y.saturating_add(1))
}

fn matches_auto_erase_foreground(
    brush: &BrushSettings,
    surf: &Surface,
    selected: bool,
    p0: &StrokePoint,
    fg: [f32; 4],
    colors: Option<crate::color_channels::ColorChannels>,
) -> bool {
    let (x, y) = (p0.x.floor() as i32, p0.y.floor() as i32);
    let c = surf.rgba(x, y);
    let format = surf.format();
    let mut px = photocraft_raster::from_rgba(&format, [fg[0], fg[1], fg[2], 1.0]);
    // The renderer's condition for painting the picked inks (`StrokeRenderer::composite`), keyed
    // on the foreground being probed.
    if let (photocraft_color::ColorMode::Cmyk, Some((rgb, inks))) = (format.mode, brush.color_cmyk)
        && rgb == [fg[0], fg[1], fg[2]]
        && let Some(channels) = px.get_mut(..4)
    {
        channels.copy_from_slice(&inks);
    }
    // Far below one 8-bit level: only the float noise of the conversion.
    let same = |a: f32, b: f32| (a - b).abs() < 1e-5;
    if let Some(colors) = colors {
        // One component holds the level the Pencil stores there (#28557).
        if let Some(level) = brush.stored_level(fg) {
            px.iter_mut().take(format.mode.color_channels()).for_each(|v| *v = level);
        }
        // Compared as stored: a CMYK or Lab pixel converted to RGB mixes in the untargeted components.
        let mut probe = Surface::new(format);
        probe.write_pixel(0, 0, &px);
        return c[3] > 0.0 && colors.indices().all(|i| same(surf.sample_channel(x, y, i), probe.sample_channel(0, 0, i)));
    }
    // An 8- or 16-bit Lab layer compares 8-bit levels, with the one nearest to the foreground. In 8 bit the Pencil may
    // store another level (`photocraft_color::lab8`), and then its own pixel does not match (#28550). In 16 bit about
    // 128 of the 32768 steps share a level; the pixel's a and b are scaled a little differently from the foreground's
    // (255 / 256), so there too the Pencil's own pixel misses for some colours (#32220). Compared as stored: outside
    // sRGB two Lab colours can read as the same RGB.
    // 16-bit strokes outside what was measured keep the exact match below (#32220). A mouse has full pressure.
    let measured_16 = !selected && !brush.behind && !brush.erase && !(p0.pressure_present && p0.pressure < 1.0);
    let levelled = match format.sample {
        photocraft_color::SampleType::U8 => true,
        photocraft_color::SampleType::U16 => measured_16,
        photocraft_color::SampleType::F32 => false,
    };
    if format.mode == photocraft_color::ColorMode::Lab
        && levelled
        && let [l, a, b, ..] = px[..]
    {
        // The 15-bit steps of a full sample: L x 327.68, (a + 128) x 128.
        const STEPS: [f32; 3] = [32768.0, 32640.0, 32640.0];
        let level = |v: f32, steps: f32| match format.sample {
            photocraft_color::SampleType::U16 => ((v * steps).round() * 255.0 / 32768.0).round(),
            _ => (v * 255.0).round(),
        };
        let pixel = surf.pixel(p0.x.floor() as i32, p0.y.floor() as i32);
        // A foreground picked as Lab is also the picked samples themselves, as the Pencil writes them (#28551), and
        // in 8 bit the Lab of its RGB stand-in as Fill and the Brush store it, which can be a level off the nearest.
        let picked = brush.picked_lab_samples([fg[0], fg[1], fg[2]]);
        let stored_too = picked.is_some() && format.sample == photocraft_color::SampleType::U8;
        return c[3] > 0.0
            && std::iter::once([l, a, b]).chain(picked).any(|lab| {
                let matches = |levels: [u8; 3]| pixel.iter().zip(STEPS).zip(levels).all(|((v, steps), want)| level(*v, steps) == f32::from(want));
                matches(photocraft_color::lab8::compared_levels(lab)) || (stored_too && matches(photocraft_color::lab8::stored_levels(lab)))
            });
    }
    let mut probe = Surface::new(format);
    probe.write_pixel(0, 0, &px);
    let picked_lab = brush.picked_lab_samples([fg[0], fg[1], fg[2]]).filter(|_| format.mode == photocraft_color::ColorMode::Lab);
    if let (Some(lab), Some(channels)) = (picked_lab, px.get_mut(..3)) {
        // Compared as stored: outside sRGB different Lab pixels read as the same RGB. The Pencil stores the picked
        // values and Fill and the Brush the Lab of the RGB colour (the first probe), so either is the foreground.
        channels.copy_from_slice(&lab);
        probe.write_pixel(1, 0, &px);
        let pixel = surf.pixel(p0.x.floor() as i32, p0.y.floor() as i32);
        return c[3] > 0.0 && (0..2).any(|x| pixel.iter().zip(probe.pixel(x, 0)).take(3).all(|(v, stored)| (v - stored).abs() < 1e-5));
    }
    let stored = probe.rgba(0, 0);
    c[3] > 0.0 && (0..3).all(|i| same(c[i], stored[i]))
}

/// The colour components Pencil Auto Erase compares: the one or two targeted ones (#28558). `None` compares
/// the whole pixel: on the composite, on masks and channels, and with more components, which were not measured.
fn auto_erase_components(s: &Session, p: &Value) -> Result<Option<crate::color_channels::ColorChannels>> {
    Ok(crate::color_channels::stroke_target(s, p)?.filter(|colors| colors.len() <= 2))
}

/// The L, a and b the foreground (`role` 0) or background (1) was picked as, when the Pencil stroke `p` paints them
/// as they are (#28551): into the pixels of an 8- or 16-bit Lab document. Lab 32-bit documents, single colour channels
/// and the Eraser's Pencil and Block modes were not measured and keep the RGB colour.
fn pencil_picked_lab(s: &Session, p: &Value, role: usize) -> Result<Option<[f32; 3]>> {
    use photocraft_color::{ColorMode, SampleType};
    let lab_doc = s.active().is_some_and(|st| st.doc.mode == ColorMode::Lab && st.doc.depth != SampleType::F32);
    if !lab_doc
        || flag(p, "erase", false)
        || flag(p, "block", false)
        || is_mask_target(p)
        || crate::channel_cmds::is_channel_target(p)
        || crate::color_channels::stroke_target(s, p)?.is_some()
    {
        return Ok(None);
    }
    Ok(s.tools.picked_role_model(role).and_then(|(model, values)| (model == photocraft_engine_core::RoleModel::Lab).then_some(values)))
}

/// The Pencil's brush: the session brush made aliased (every pixel fully painted or untouched,
/// dabs on the pixel grid), hard and at full flow, with the options-bar mode.
fn pencil_brush(s: &Session, p: &Value) -> Result<BrushSettings> {
    let mut brush = pencil_shape(with_blend_mode(s, resolve_brush(s, p, "paint.pencil")?, p, true), p)?;
    // The Pencil's Opacity acts in steps of 1/255 at every depth: 50 % is 128/255 (#28565). The
    // Eraser's Pencil mode was not measured, and a 50 % switch compares the Opacity as it is set.
    if !brush.erase && !pencil_opacity_is_switch(s, p, brush.mode) {
        brush.opacity = (brush.opacity * 255.0).round() / 255.0;
    }
    // Brush Settings shows Transfer as on for the Pencil while Pressure for Opacity is on (#20502), so its
    // jitters and other controls apply with the stored check off too (#23682). The Eraser's Pencil mode and
    // the Brush keep the stored check, which their panel shows.
    if brush.pressure_opacity && !brush.erase {
        brush.transfer.enabled = true;
    }
    let block = flag(p, "block", false);
    if block {
        brush.smoothing.enabled = false;
    }
    // A mask, an alpha channel or Quick Mask takes the reference grey level (#28555, #28556).
    if is_mask_target(p) || crate::channel_cmds::is_channel_target(p) {
        if !brush.erase
            && let Some(gray) = pencil_gray_on_target(s, p)
        {
            // Color Dynamics mixes and jitters the colours as picked, and each result takes the grey.
            if brush.color_dynamics.enabled {
                brush.target_color = Some(gray);
            } else {
                brush.color = gray.apply(brush.color);
            }
        }
        return Ok(brush);
    }
    // A colour given with the command is RGB; only the foreground itself has a picked Lab value.
    if p.get("color").is_none_or(Value::is_null) {
        let rgb = [brush.color[0], brush.color[1], brush.color[2]];
        brush.color_lab = pencil_picked_lab(s, p, 0)?.map(|lab| (rgb, lab));
    }
    let colors = crate::color_channels::stroke_target(s, p)?;
    // The Eraser's Pencil and Block modes and a stroke into single colour channels were not measured (#28550).
    brush.lab8_levels = colors.is_none() && !brush.erase && !block;
    if colors.is_none() {
        brush.color = pencil_gray_in_doc(s, brush.color);
    } else if let Some(set) = colors.filter(|set| set.len() == 1)
        && !brush.erase
        && !block
    {
        pencil_one_component(s, &mut brush, set);
    }
    // One channel multiplies by the colour's grey level, so without one (Auto Erase) it stays on RGB (#32735).
    // 32 bit was not measured.
    brush.native_multiply = !brush.erase
        && !block
        && s.active().is_some_and(|st| st.doc.depth != photocraft_color::SampleType::F32)
        && (brush.component_level.is_some() || colors.is_none_or(|set| set.len() > 1));
    Ok(brush)
}

/// The RGB formula for the Pencil's level on one colour component of `doc`, in 8-bit steps in an 8-bit document.
fn one_component_luma(doc: &photocraft_doc::Document) -> TargetColor {
    TargetColor::new(if doc.depth == photocraft_color::SampleType::U8 { mask_rgb_gray } else { mask_rgb_gray_deep })
}

/// The Pencil's grey level on one targeted colour component (#17566, #28557); the channel writeback keeps the
/// other components. RGB and Lab take the RGB formula ([`mask_rgb_gray`], [`mask_rgb_gray_deep`]), which a Lab
/// component stores as it is (black in `a` is -128; in 16 bit `a` and `b` rescale to their 65280 top, except in Multiply,
/// which takes the level as a factor). CMYK takes the level in the working gray space, in 8-bit
/// steps also in 16 bit, stored as ink (1 - level). 32-bit CMYK and Lab and the other modes were not measured and
/// keep the colour's own component. With Color Dynamics each dab's colour takes its level.
fn pencil_one_component(s: &Session, brush: &mut BrushSettings, component: crate::color_channels::ColorChannels) {
    use photocraft_color::{BlendMode, ColorMode, SampleType};
    let Some(doc) = s.active().map(|st| &st.doc) else { return };
    let luma = one_component_luma(doc);
    match doc.mode {
        ColorMode::Rgb if brush.color_dynamics.enabled => brush.target_color = Some(luma),
        ColorMode::Rgb => brush.color = luma.apply(brush.color),
        // The measured 16-bit `a` and `b` count 256 steps per unit from -128 (22360 is -40.7), so 65280 is the top
        // of the scale the document keeps as 0..1. Multiply takes the level as a factor, which is not rescaled.
        ColorMode::Lab if doc.depth == SampleType::U16 && !component.contains(0) && brush.mode != BlendMode::Multiply => {
            brush.component_level = Some(TargetColor::new(move |c| {
                let level = (luma.apply(c)[0] * (65535.0 / 65280.0)).min(1.0);
                [level, level, level, c[3]]
            }));
        }
        ColorMode::Lab if doc.depth != SampleType::F32 => brush.component_level = Some(luma),
        ColorMode::Cmyk if doc.depth != SampleType::F32 => {
            brush.component_level = pencil_managed_mask_gray(s, doc).map(|gray| {
                TargetColor::new(move |c| {
                    let ink = 1.0 - (gray.apply(c)[0] * 255.0).round() / 255.0;
                    [ink, ink, ink, c[3]]
                })
            });
        }
        _ => {}
    }
}

/// The Pencil's colour (straight RGB in the RGB working space) as a Grayscale document takes it
/// (#17559): converted through `craft-cms` (relative colorimetric, black point compensation) into
/// the document's gray, not the Rec. 601 luma sum. In 8 and 16 bit that is the document's own
/// gray profile (RGB 30,120,200 becomes 63.5 % ink, as the reference paints it); in 32 bit the
/// linear version of it, as the 32-bit document stores linear light (82.7 % ink). An 8-bit Monotone
/// document (a Duotone with one ink) takes the same grey as an 8-bit Grayscale one (#27177). It is returned
/// as equal R, G and B, so the pixel conversion keeps it. Other modes, a failed conversion, and
/// Grayscale documents outside the default gray working space (not measured) keep the colour.
fn pencil_gray_in_doc(s: &Session, c: [f32; 4]) -> [f32; 4] {
    use crate::color_cmds::ColorExt;
    use photocraft_color::{ColorMode, SampleType};
    let monotone = |doc: &Document| doc.mode == ColorMode::Duotone && doc.depth == SampleType::U8 && doc.duotone.as_ref().is_some_and(|d| d.inks.len() == 1);
    let Some(st) = s.active().filter(|st| st.doc.mode == ColorMode::Grayscale || monotone(&st.doc)) else { return c };
    let default_gray = craft_cms::Builtin::DotGain20Compat;
    let doc_profile = crate::color_cmds::document_profile(&st.doc);
    if s.color().settings.working_gray != default_gray.id() || doc_profile.content_hash() != default_gray.profile().content_hash() {
        return c;
    }
    let dst = if st.doc.depth == SampleType::F32 { std::sync::Arc::new(craft_cms::builtin::linear_gray().clone()) } else { doc_profile };
    rgb_to_gray_profile(s, &dst).map_or(c, |gray| gray.apply(c))
}

/// The Brush's colour on a mask or channel target:
/// - In an 8- or 16-bit Grayscale document (#17644), a layer mask takes the foreground's grey in
///   the document's grey space ([`pencil_gray_in_doc`]), as the reference paints it (RGB 0,200,0
///   writes 153 with the default Dot Gain 20 % profile).
/// - In Quick Mask of an 8-bit Multichannel document (#28476) the foreground's grey in the working
///   gray space, on a whole level. A scripted polygon fill was not measured and keeps its colour.
/// - In an 8- or 16-bit RGB document (#17637), a non-group layer mask (pixel or adjustment layer),
///   an alpha or spot channel, or Quick Mask takes the flat reference grey level ([`mask_rgb_gray`]).
/// - An ink of a Multichannel document and a spot channel of any mode (RGB included, at its own depth: the flat
///   8-bit level in 8 bit, the deep one above) take the grey of [`ink_grey`](crate::channel_cmds::ink_grey)
///   (#27178, #28466, #28467), also in a 32-bit document where that grey was measured. With Color Dynamics each
///   dab's colour takes it after the dynamics.
/// - A single native RGB8 colour channel (#17643) takes that same grey; channel writeback
///   preserves every other component and alpha. Composite and multiple-component targets keep RGB.
///
/// The Eraser (it paints the background colour), smart filter masks, group masks, 32-bit
/// documents (except the spot channels above) and CMYK/Lab modes (not measured) keep the colour.
pub(super) fn mask_gray_in_doc(s: &Session, p: &Value, mut brush: BrushSettings) -> BrushSettings {
    use crate::channel_cmds::{Target, target_of};
    use photocraft_color::{ColorMode, SampleType};

    if brush.erase {
        return brush;
    }
    let Some(st) = s.active() else { return brush };
    let spot = crate::channel_cmds::is_spot_target(&st.doc, p);
    // Only a spot channel or ink whose grey was measured is converted in a 32-bit document.
    if st.doc.depth == SampleType::F32 && !spot {
        return brush;
    }
    let target = target_of(p);
    if st.doc.mode == ColorMode::Multichannel && target == Target::QuickMask && st.doc.depth == SampleType::U8 && !flag(p, "fill", false) {
        brush.color = working_gray_level(s, brush.color).unwrap_or(brush.color);
    } else if st.doc.mode == ColorMode::Grayscale && target == Target::Mask {
        brush.color = pencil_gray_in_doc(s, brush.color);
    } else if spot {
        if let Some(gray) = pencil_gray_on_target(s, p) {
            // Color Dynamics varies the colour as picked; each dab takes the grey, as the Pencil's do.
            if brush.color_dynamics.enabled {
                brush.target_color = Some(gray);
            } else {
                brush.color = gray.apply(brush.color);
            }
        }
    } else if st.doc.mode == ColorMode::Rgb {
        let measured = match target {
            // Scripted polygon fills use a separate renderer and retain their existing colour.
            Target::Pixels => {
                st.doc.depth == SampleType::U8
                    && !flag(p, "fill", false)
                    && crate::color_channels::target(s, p).ok().flatten().is_some_and(|colors| colors.len() == 1)
            }
            _ => is_measured_mask_target(s, p),
        };
        if measured {
            brush.color = mask_rgb_gray(brush.color);
        }
    }
    brush
}

/// `c` (straight RGB in the RGB working space) as its grey in the working gray space, relative
/// colorimetric with black point compensation, on a whole 8-bit level, so that a dab stays flat.
/// `None` when the conversion fails.
fn working_gray_level(s: &Session, c: [f32; 4]) -> Option<[f32; 4]> {
    use crate::color_cmds::ColorExt;
    use photocraft_color::ColorMode;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let t = craft_cms::cached(&s.color().working(ColorMode::Rgb), &s.color().working(ColorMode::Grayscale), opts).ok()?;
    let mut out = [0.0f32; 16];
    t.eval(&[c[0], c[1], c[2]], &mut out).ok()?;
    let g = out[0].is_finite().then(|| (out[0].clamp(0.0, 1.0) * 255.0).round() / 255.0)?;
    Some([g, g, g, c[3]])
}

/// `brush` with the Pencil's hard, aliased tip, or the Eraser's Block (`"block": true`).
pub(crate) fn pencil_shape(mut brush: BrushSettings, p: &Value) -> Result<BrushSettings> {
    if flag(p, "block", false) {
        return block_brush(brush, p);
    }
    brush.aliased = true;
    if brush.square {
        // Only the Block's square may be smaller than a pixel.
        brush.size = brush.size.max(1.0);
    }
    if num(p, "hardness").is_none() {
        // The tip's Hardness still drops a few rim pixels in 8-bit RGB (#17699).
        brush.pencil_rim_hardness = Some(brush.hardness);
        brush.hardness = 1.0;
    }
    // Erase to History was not measured with a lower hardness and keeps the hard rim, also when
    // the hardness comes with the command (as the Eraser's options bar sends it).
    if flag(p, "eraseToHistory", false) {
        brush.pencil_rim_hardness = Some(1.0);
    }
    if num(p, "flow").is_none() {
        brush.flow = 1.0;
    }
    // The Pencil ignores Flow Jitter (its Brush Settings block is locked): the stroke paints
    // without it, the saved brush keeps its value for the Brush.
    brush.transfer.flow = photocraft_paint::brush::Dynamic::default();
    Ok(brush)
}

/// Edge of the Eraser's Block in screen pixels (Photoshop): constant on screen, so it covers
/// `BLOCK_SCREEN_PX / zoom` document pixels.
pub const BLOCK_SCREEN_PX: f64 = 16.0;

/// The Eraser's Block edge in document pixels at view `zoom`: `16 / zoom`, not rounded (a zoom
/// that is not a positive number counts as 100 %). Each square's edges are rounded on their own
/// around the pointer ([`photocraft_paint::block_square`], #17667), so above 1600 %, where the
/// edge is under a pixel, a square can cover nothing (#28498).
///
/// `zoom` is in screen points per document pixel. At 33.33 % and 66.67 % on a display with a `display_scale` of 1 the
/// measured edges apply instead (#21054); a scaled display reaches the same `zoom` at other view zooms, where the
/// square is the plain `16 / zoom`.
pub fn block_size(zoom: f64, display_scale: f64) -> f32 {
    let zoom = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
    // Any zoom shown as 33.33 % or 66.67 %, typed or from the zoom steps.
    let at = |step: f64| display_scale == 1.0 && (zoom - step).abs() < 5e-5;
    if at(1.0 / 3.0) {
        return photocraft_paint::BLOCK_EDGE_AT_ONE_THIRD;
    }
    if at(2.0 / 3.0) {
        return photocraft_paint::BLOCK_EDGE_AT_TWO_THIRDS;
    }
    let size = (BLOCK_SCREEN_PX / zoom).clamp(f64::from(photocraft_paint::MIN_BLOCK_EDGE), f64::from(photocraft_paint::brush::MAX_BRUSH_SIZE)) as f32;
    // Rounding noise in a zoom of 1600 % must not let a click miss.
    let size = if (size - 1.0).abs() < 1e-5 { 1.0 } else { size };
    // That value is the measured case's own (see its docs).
    if size == photocraft_paint::BLOCK_EDGE_AT_ONE_THIRD { size.next_up() } else { size }
}

/// The Eraser's Block mode (`"block": true`): a hard, aliased square of
/// [`BLOCK_SCREEN_PX`] screen pixels at the stroke's `"zoom"`, the screen pixels from 7 before
/// each point to 8 after it, mapped to document pixels with each edge rounded on its own
/// ([`photocraft_paint::block_square`]). Size, opacity, flow, hardness and dynamics don't apply.
/// Colour, erase, smoothing and the seed are the resolved brush's.
fn block_brush(b: BrushSettings, p: &Value) -> Result<BrushSettings> {
    let positive = |key: &str| match p.get(key) {
        None => Ok(1.0),
        Some(v) => v.as_f64().filter(|z| z.is_finite() && *z > 0.0).ok_or_else(|| bad("paint.pencil", format!("`{key}` must be a positive number"))),
    };
    let size = block_size(positive("zoom")?, positive("displayScale")?);
    Ok(BrushSettings {
        size,
        aliased: true,
        square: true,
        block: true,
        pressure_size: false,
        pressure_opacity: false,
        // One dab per screen pixel along the segment (at least one per document pixel when zoomed in) sweeps the
        // square with edges straight to the pixel (#17666); a 4 px step steps them. A step of a whole document
        // pixel at any zoom would stamp a zoomed-out square (up to 100 px, 10,000 pixels a dab) once per
        // document pixel of path, many times slower, so the step grows with the square: `size / 16` document
        // pixels, a screen pixel. The walker's `end_step` (#17667) puts the last dab on the segment's end, so
        // the full square is there.
        // Below one document pixel the step stays a screen pixel: a longer one steps over pixels (#28498).
        spacing: if size < 1.0 { 1.0 / BLOCK_SCREEN_PX as f32 } else { (1.0 / size).clamp(1.0 / BLOCK_SCREEN_PX as f32, 0.25) },
        color: b.color,
        color_cmyk: b.color_cmyk,
        background: b.background,
        erase: b.erase,
        smoothing: b.smoothing,
        seed: b.seed,
        ..BrushSettings::default()
    })
}

/// Is the stroke in Photoshop's Clear painting mode (`"mode": "clear"`, #3439)? It erases with the
/// Brush's or Pencil's own brush; unlike a blend mode it is not a layer mode, so it is not a
/// [`photocraft_color::BlendMode`].
fn clear_mode(p: &Value) -> bool {
    p.get("mode").and_then(Value::as_str).is_some_and(|m| m.eq_ignore_ascii_case("clear"))
}

/// Applies the options-bar blend `mode` to a brush. `"mode"` accepts any blend-mode name
/// (normal|multiply|screen|…), or `behind` to paint beneath existing pixels, or `clear` to erase with the brush. The Eraser has no blend mode in
/// Photoshop, so it is forced to Normal.
fn with_blend_mode(s: &Session, mut b: BrushSettings, p: &Value, target_fallback: bool) -> BrushSettings {
    let mode = p.get("mode").and_then(Value::as_str);
    let clear = clear_mode(p);
    let explicit_behind = mode.is_some_and(|m| m.eq_ignore_ascii_case("behind"));
    let blend = mode.and_then(crate::commands::parse_blend);
    let behind = explicit_behind || (b.behind && blend.is_none() && !clear);
    // An explicit Erase still takes precedence. The canvas uses it for held Clear and the Eraser;
    // a stored Pencil Clear arrives as a mode only. Filled polygons keep their separate contract.
    let fallback = target_fallback && !b.erase && (clear || behind) && !flag(p, "fill", false) && refuses_stroke_mode(s, p, behind);
    b.erase |= clear && !fallback;
    if b.erase || fallback {
        b.mode = photocraft_color::BlendMode::Normal;
        b.behind = false;
    } else if explicit_behind {
        b.mode = photocraft_color::BlendMode::Normal;
        b.behind = true;
    } else if let Some(m) = blend {
        b.mode = m;
        b.behind = false;
    }
    b
}

/// A layer mask, an alpha channel, the Quick Mask, the Background and transparency-protected pixels
/// refuse the stored mode (#17552, #28569). RGB/32 Behind on a protected layer and separate colour
/// channels retain their existing rendering. `behind` is Behind, otherwise Clear.
/// The canvas asks this at a Pencil press: a refused mode paints as Normal, so the stroke takes
/// Normal's Auto Erase ⇧-click chain.
pub fn refuses_stroke_mode(s: &Session, p: &Value, behind: bool) -> bool {
    use crate::channel_cmds::{Target, target_of};
    use photocraft_color::{ColorMode, SampleType};

    let Some(st) = s.active() else { return false };
    let rgb32_behind = behind && st.doc.mode == ColorMode::Rgb && st.doc.depth == SampleType::F32;
    match target_of(p) {
        Target::Mask | Target::Alpha(_) | Target::QuickMask => true,
        Target::Pixels if crate::color_channels::target(s, p).is_ok_and(|channels| channels.is_none()) => {
            layer_id(s, p).is_ok_and(|id| if rgb32_behind { st.doc.is_background(id) } else { st.doc.effective_locks(id).transparency })
        }
        _ => false,
    }
}

/// [`with_blend_mode`] for the Brush: in Indexed Color, Multiply / Darken / Behind (greyed in the
/// Mode list but still settable by command, a stored brush or a preset) paint as Threshold; in
/// Bitmap, Multiply does the same (#17604). Dissolve keeps its mode, also with `behind` set.
/// The remap applies only to the pixel targets selected by [`threshold_mode`].
fn with_brush_blend_mode(s: &Session, b: BrushSettings, p: &Value) -> BrushSettings {
    use photocraft_color::{BlendMode, ColorMode};

    let threshold = threshold_mode(s, p);
    // Keep Main's existing mode behavior for whole Indexed and Bitmap Brush pixel targets.
    let mut b = with_blend_mode(s, b, p, threshold.is_none());
    let as_threshold = !b.erase
        && match threshold {
            Some(ColorMode::Indexed) => b.mode != BlendMode::Dissolve && (b.behind || matches!(b.mode, BlendMode::Multiply | BlendMode::Darken)),
            Some(ColorMode::Bitmap) => b.mode == BlendMode::Multiply,
            _ => false,
        };
    if as_threshold {
        b.mode = BlendMode::Normal;
        b.behind = false;
    }
    b
}

/// The document's mode when `p` paints the layer pixels of an Indexed Color or Bitmap document as
/// a whole, where the Brush paints by Threshold (#17602, #17604); `None` for other modes and for a
/// mask, an alpha channel or a selection of colour channels (those are gray).
fn threshold_mode(s: &Session, p: &Value) -> Option<photocraft_color::ColorMode> {
    let mode = s.active()?.doc.mode;
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let colors = matches!(crate::color_channels::target(s, p), Ok(Some(_)));
    (matches!(mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap) && pixels && !colors).then_some(mode)
}

/// When a stroke gets its first dab only although its path reaches past that dab: the distance
/// in pixels between dabs, as the paint crate steps them (`size × spacing` at the first point's
/// pressure), is longer than the whole path. A large brush with a large `spacing` does that
/// without any other sign (#8389). Returns that pitch and a warning naming it; `None` when the
/// stroke keeps its coverage or Spacing is off (dabs then follow the stroke's speed, not a pitch).
/// Whether the first dab covers the path is judged by that dab's own diameter, so a light first
/// point that shrinks a pressure-sized dab still warns.
fn spacing_warning(brush: &BrushSettings, pts: &[StrokePoint]) -> Option<(f64, String)> {
    use photocraft_paint::dynamics::{DabBuilder, StepInput, apply_pose, base_diameter};
    let brush = brush.bounded_for_render();
    let first = pts.first()?;
    if !brush.spacing_enabled {
        return None;
    }
    let first = apply_pose(&brush, *first);
    let pitch = DabBuilder::new(&brush).step_len(&first);
    let step = StepInput { point: first, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false };
    let diameter = base_diameter(&brush, &step).max(1.0);
    let length: f64 = pts.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).filter(|d| d.is_finite()).sum();
    (length > f64::from(diameter) / 2.0 && pitch > length).then(|| {
        let dab = if (diameter - brush.size).abs() < 0.05 { format!("size {}", brush.size) } else { format!("the first dab's {diameter:.1} px (size {} at its pressure)", brush.size) };
        let warning = format!(
            "spacing {} × {dab} puts dabs {pitch:.1} px apart, more than the {length:.1} px path, so the stroke got only its first dab; lower `spacing` for a continuous stroke",
            brush.spacing
        );
        (pitch, warning)
    })
}

/// The colour pair an alpha channel takes while it is targeted together with colour channels (#28560):
/// the one of several targeted inks or alpha channels, not the pair the swatches show. Nothing sets that
/// pair yet (#28469), so it holds its defaults.
const SEVERAL_CHANNELS_COLORS: [[f32; 4]; 2] = photocraft_engine_core::ToolState::PIXEL_COLORS;

/// Run `paint` for the stroke `p`, then once more on the alpha channel targeted together with the colour
/// channels, if there is one. Both are one history step; when the second fails the first is taken back.
/// The alpha channel always takes the several-channels pair, so the stroke's own `color` is left out of
/// its pass. A `fill` paints the colour channels only.
fn with_joint_alpha(s: &mut Session, p: &Value, paint: impl Fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let joint = crate::channel_cmds::joint_alpha_of_stroke(s, p).filter(|_| !flag(p, "fill", false));
    let Some(alpha) = joint else { return paint(s, p) };
    let checkpoint = s.active().cloned().ok_or(EngineError::NoDocument)?;
    let key = s.coalesce_request.clone();
    s.coalesce_request = Some(key.clone().unwrap_or_else(|| format!("joint-alpha:{:?}:{}", checkpoint.doc.id, checkpoint.revision)));
    let result = paint(s, p).and_then(|mut painted| {
        let mut on_alpha = p.clone();
        if let Some(params) = on_alpha.as_object_mut() {
            params.remove("color");
        }
        on_alpha["target"] = json!({ "channel": alpha });
        let shown = ([s.tools.foreground, s.tools.background], s.tools.cmyk_roles[0]);
        [s.tools.foreground, s.tools.background] = SEVERAL_CHANNELS_COLORS;
        s.tools.cmyk_roles[0] = [None; 2];
        // A panic here would leave the colour pass committed and the swapped pair set: it is caught so
        // both are put back below, and the stroke fails as one.
        let second = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paint(s, &on_alpha))).unwrap_or_else(|_| {
            Err(EngineError::Other("the stroke on the alpha channel failed with an internal error (logged); the document is unchanged".into()))
        });
        ([s.tools.foreground, s.tools.background], s.tools.cmyk_roles[0]) = shown;
        second?;
        painted["jointAlpha"] = json!(alpha);
        Ok(painted)
    });
    s.coalesce_request = key;
    if result.is_err()
        && let Some(st) = s.active_mut()
    {
        *st = checkpoint;
    }
    result
}

/// `paint.stroke`: the Brush (and Eraser) tool. When the spacing left the stroke with its first
/// dab only, the result also has the dab `pitch` in pixels and `warnings` saying so (#8389).
pub fn paint_stroke(s: &mut Session, p: &Value) -> Result<Value> {
    with_joint_alpha(s, p, paint_stroke_on_target)
}

fn paint_stroke_on_target(s: &mut Session, p: &Value) -> Result<Value> {
    let pts = parse_points(p, "paint.stroke")?;
    if let Some(id) = stroke_layer_target(s, p)? {
        let brush = resolve_brush(s, p, "paint.stroke")?;
        return add_vector_stroke(s, p, id, brush, &pts);
    }
    let brush = mask_gray_in_doc(s, p, with_brush_blend_mode(s, resolve_brush(s, p, "paint.stroke")?, p));
    let label = if brush.erase && !clear_mode(p) { "Eraser" } else { "Brush Tool" };
    if flag(p, "fill", false) {
        // The command's guard admits a Multichannel document for the Eraser. A fill has no ink
        // behaviour, so it is refused there, not painted onto the empty layer (the reference is unmeasured).
        if ink_erase_grey(s, p, &brush, s.tools.background)?.is_some() {
            return Err(bad(
                "paint.stroke",
                "\"fill\" can't erase the channels of a Multichannel document; erase with a stroke, or select the region and delete it",
            ));
        }
        return fill_region(s, p, label, brush, pts);
    }
    let warning = spacing_warning(&brush, &pts);
    let mut r = stroke_with(s, "paint.stroke", p, label, brush, pts, false)?;
    if let Some((pitch, warning)) = warning {
        r["pitch"] = json!(pitch);
        r["warnings"] = json!([warning]);
    }
    Ok(r)
}

/// The stroke layer whose strokes `paint.stroke` adds to: the target layer's own content (not its
/// mask or a channel) when that layer is a stroke layer.
fn stroke_layer_target(s: &Session, p: &Value) -> Result<Option<photocraft_doc::LayerId>> {
    use crate::channel_cmds::{Target, target_of};
    if target_of(p) != Target::Pixels || crate::color_channels::stroke_target(s, p)?.is_some() {
        return Ok(None);
    }
    let Some(st) = s.active() else { return Ok(None) };
    let Ok(id) = layer_id(s, p) else { return Ok(None) };
    Ok(crate::stroke_layer::is_stroke_layer(&st.doc, id).then_some(id))
}

/// `paint.stroke` on a stroke layer (#6821): the stroke is kept as its points `pts`, each with the
/// dab width and opacity the brush gives it there ([`vector_stroke`]), instead of being painted
/// into pixels. With Symmetry on, its mirrored strokes are added in the same history step, as the
/// pixel Brush paints them. What a stroke layer cannot keep is refused with what to do instead,
/// never dropped: the Eraser and Clear, Fill, brush settings the path can't keep
/// ([`unkept_setting`]), Spacing above 100 %, a blend mode other than Normal (Behind included),
/// Flow below 100 %, Lock Transparent Pixels and an active selection, which can't cut a path.
fn add_vector_stroke(s: &mut Session, p: &Value, id: photocraft_doc::LayerId, brush: BrushSettings, pts: &[StrokePoint]) -> Result<Value> {
    if brush.erase || clear_mode(p) {
        return Err(bad("paint.stroke", "the Eraser can't erase on a stroke layer yet; rasterize the layer (Layer › Rasterize › Layer) to erase its pixels"));
    }
    if flag(p, "fill", false) {
        return Err(bad("paint.stroke", "\"fill\" is not available on a stroke layer, which keeps each stroke as its points"));
    }
    // A selection can't cut a path: the whole stroke would be kept, outside the selection too.
    if s.active().is_some_and(|st| st.doc.selection.is_some()) {
        return Err(bad(
            "paint.stroke",
            "a stroke layer keeps whole strokes, which a selection can't limit; deselect (Select › Deselect) to add the stroke, or rasterize the layer (Layer › Rasterize › Layer) to paint inside the selection",
        ));
    }
    // A stroke keeps a round, anti-aliased tip: a sampled tip, an elliptical one, the Pencil's
    // aliased edge or its square would be drawn round, so they are refused.
    if brush.aliased || brush.square || !matches!(&*brush.tip, photocraft_paint::brush::TipShape::Round) || brush.roundness < 1.0 {
        return Err(bad(
            "paint.stroke",
            "a stroke layer draws round, anti-aliased brush tips only; choose a round tip with 100 % roundness, or rasterize the layer (Layer › Rasterize › Layer) to paint with this tip",
        ));
    }
    if let Some(setting) = unkept_setting(&brush) {
        return Err(bad(
            "paint.stroke",
            format!(
                "a stroke layer keeps each stroke as one smooth path and can't keep {setting}; turn it off in the Brush Settings panel, or rasterize the layer (Layer › Rasterize › Layer) to paint with it"
            ),
        ));
    }
    // Above 100 % the pixel Brush's dabs stand apart; a swept path would join them into a line.
    if brush.spacing_enabled && brush.spacing > 1.0 {
        return Err(bad(
            "paint.stroke",
            "a stroke layer draws each stroke as one continuous line and can't keep Spacing above 100 %; set Spacing to 100 % or less in the Brush Settings panel, or rasterize the layer (Layer › Rasterize › Layer) to paint separate dabs",
        ));
    }
    // The mode the stroke would paint in: the command's `mode`, else the brush's own (a preset's).
    let brush = with_brush_blend_mode(s, brush, p);
    if brush.behind || brush.mode != photocraft_color::BlendMode::Normal {
        let mode = if brush.behind { "Behind".to_string() } else { format!("{:?}", brush.mode) };
        return Err(bad(
            "paint.stroke",
            format!(
                "a stroke layer draws its strokes in Normal mode, not {mode}; set the brush to Normal and the layer's blend mode in the Layers panel, or rasterize the layer (Layer › Rasterize › Layer) to paint in {mode}"
            ),
        ));
    }
    // The path the brush follows: the input smoothed and its corners rounded as the pixel Brush
    // does, also at 0 % (so a quick curve is not kept as a polygon).
    let smoothed = photocraft_paint::dynamics::DabGenerator::smoothed_path(&brush, num(p, "zoom").unwrap_or(1.0), pts);
    let pts = smoothed.as_slice();
    let symmetry = s.active().and_then(|st| st.symmetry.clone());
    let mut passes = vec![pts.to_vec()];
    if let Some(axis) = &symmetry {
        passes.extend(axis.reflected_passes(pts).into_iter().filter(|q| crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(pts, q)));
    }
    let color = stroke_color(s, &brush);
    // One gesture is one stroke, its Symmetry copies parts of it: where they overlap they cover
    // once at the stroke's opacity, as the pixel Brush's copies do.
    let mut stroke: Option<photocraft_doc::VectorStroke> = None;
    for pass in &passes {
        let next = vector_stroke(&brush, color, pass)?;
        match &mut stroke {
            None => stroke = Some(next),
            Some(st) => {
                let points = std::sync::Arc::make_mut(&mut st.points);
                std::sync::Arc::make_mut(&mut st.parts).push(u32::try_from(points.len()).map_err(|_| bad("paint.stroke", "too many points in one stroke"))?);
                points.extend(next.points.iter().copied());
            }
        }
    }
    let dmg = crate::stroke_layer::add_strokes(s, id, stroke.into_iter().collect(), "Brush Tool")?;
    let mut r = damage_json(s, dmg);
    r["layer"] = json!(id.0);
    Ok(r)
}

/// The first brush setting in use that changes the pixel Brush's dabs in a way a stroke-layer
/// stroke can't keep (#6821): it keeps one colour and, per point, the width and opacity before any
/// random jitter, swept along one path. Settings that can't change a dab (a jitter whose Minimum is
/// 100 %, a section turned on with nothing in it set) are not refused.
fn unkept_setting(brush: &BrushSettings) -> Option<&'static str> {
    let sd = &brush.shape_dynamics;
    let tr = &brush.transfer;
    let sc = &brush.scattering;
    let cd = &brush.color_dynamics;
    let checks = [
        (sd.enabled && sd.size.jitter > 0.0 && sd.size.minimum < 1.0, "Shape Dynamics' Size Jitter"),
        (sd.enabled && sd.roundness.is_active() && sd.roundness.minimum < 1.0, "Shape Dynamics' Roundness Jitter or Control"),
        (tr.enabled && tr.opacity.jitter > 0.0 && (brush.pressure_opacity || tr.opacity.minimum < 1.0), "Transfer's Opacity Jitter"),
        (sc.enabled && (sc.scatter.jitter > 0.0 || sc.count > 1 || sc.count_jitter.is_active()), "Scattering"),
        (brush.texture.enabled, "Texture"),
        (brush.dual_brush.enabled, "Dual Brush"),
        (
            cd.enabled && (cd.fg_bg.is_active() || cd.hue_jitter != 0.0 || cd.saturation_jitter != 0.0 || cd.brightness_jitter != 0.0 || cd.purity != 0.0),
            "Color Dynamics",
        ),
        (brush.noise, "Noise"),
        (brush.wet_edges, "Wet Edges"),
        (brush.build_up, "Build-up"),
    ];
    checks.into_iter().find_map(|(on, name)| on.then_some(name))
}

/// The colour a stroke-layer stroke keeps (#6821): `brush`'s colour as the samples the pixel Brush
/// paints in the document's colour model, converted through the document's CMYK profile, with a
/// colour picked as CMYK keeping its inks. Every redraw then gives the pixels the pixel Brush
/// would, whatever profile is in effect when it runs.
fn stroke_color(s: &Session, brush: &BrushSettings) -> photocraft_color::Color {
    let Some(fmt) = s.active().map(|d| d.doc.pixel_format()) else {
        let [r, g, b, a] = brush.color;
        return photocraft_color::Color::rgba(r, g, b, a);
    };
    let mut px = [0.0f32; 8];
    let cmyk = doc_cmyk_space(s);
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || photocraft_raster::from_rgba_into(&fmt, brush.color, &mut px));
    if let (photocraft_color::ColorMode::Cmyk, Some((rgb, inks))) = (fmt.mode, brush.color_cmyk)
        && rgb == [brush.color[0], brush.color[1], brush.color[2]]
    {
        px[..4].copy_from_slice(&inks);
    }
    let mut c = [0.0f32; 4];
    c.iter_mut().zip(px.iter().take(fmt.mode.color_channels())).for_each(|(o, v)| *o = *v);
    photocraft_color::Color { mode: fmt.mode, c, alpha: brush.color[3] }
}

/// The stroke-layer stroke `brush` draws through `pts` (#6821): each point with the dab diameter
/// and opacity the brush gives a dab there before its random jitter, through the same controls
/// the pixel Brush evaluates ([`photocraft_paint::dynamics::base_diameter`] for Shape Dynamics'
/// Size Control and Pressure for Size; Opacity times [`photocraft_paint::dynamics::steady_opacity`]
/// for Transfer's Opacity Control and Pressure for Opacity). A Fade counts the pixel Brush's dabs
/// ([`with_fade_knots`]). Flow has no stroke-layer counterpart (a stroke covers each pixel once),
/// so Flow below 100 % at any point, or a Flow Jitter that can lower it, is refused rather than
/// ignored.
fn vector_stroke(brush: &BrushSettings, color: photocraft_color::Color, pts: &[StrokePoint]) -> Result<photocraft_doc::VectorStroke> {
    use photocraft_paint::dynamics::{StepInput, apply_pose, base_diameter, steady_flow, steady_opacity};
    const NO_FLOW: &str = "a stroke layer draws each stroke at its Opacity and has no Flow; set Flow to 100 % (and turn off Transfer's Flow Control and Flow Jitter), or rasterize the layer (Layer › Rasterize › Layer) to paint with Flow";
    let tr = &brush.transfer;
    if tr.enabled && tr.flow.jitter > 0.0 && tr.flow.minimum < 1.0 {
        return Err(bad("paint.stroke", NO_FLOW));
    }
    // Brush Pose stands in for the pen data a point lacks (or overrides it), as for the pixel Brush.
    let posed: Vec<StrokePoint> = pts.iter().map(|q| apply_pose(brush, *q)).collect();
    let pts = with_fade_knots(brush, &posed);
    // Visual direction of travel (counter-clockwise, y up), as the pixel Brush measures it.
    let direction = |a: &StrokePoint, b: &StrokePoint| (-(b.y - a.y)).atan2(b.x - a.x) as f32;
    let moved = |a: &StrokePoint, b: &StrokePoint| (b.x - a.x).hypot(b.y - a.y) > 0.0;
    let initial = pts.windows(2).find_map(|w| match w {
        [(a, _), (b, _)] if moved(a, b) => Some(direction(a, b)),
        _ => None,
    });
    let initial = initial.unwrap_or(0.0);
    let opacity = brush.opacity.clamp(0.0, 1.0);
    let mut heading = initial;
    let mut points = Vec::with_capacity(pts.len());
    for (i, (q, step)) in pts.iter().enumerate() {
        if let Some((prev, _)) = i.checked_sub(1).and_then(|j| pts.get(j))
            && moved(prev, q)
        {
            heading = direction(prev, q);
        }
        let step = StepInput { point: *q, direction: heading, initial_direction: initial, step: *step, path: 0.0, timed: false };
        if steady_flow(brush, &step) < 1.0 - 1e-6 {
            return Err(bad("paint.stroke", NO_FLOW));
        }
        points.push(photocraft_doc::StrokePoint {
            x: q.x as f32,
            y: q.y as f32,
            width: base_diameter(brush, &step).max(0.0),
            opacity: (opacity * steady_opacity(brush, &step)).clamp(0.0, 1.0),
        });
    }
    Ok(photocraft_doc::VectorStroke { points: std::sync::Arc::new(points), color, hardness: brush.hardness.clamp(0.0, 1.0), parts: std::sync::Arc::default() })
}

/// The steps over which a Fade control in use changes a stroke-layer point's width, opacity or
/// flow: the most of Shape Dynamics' Size and Transfer's Opacity and Flow Fade steps, at least 1
/// (a Fade of 0 steps ends at the first step after the start, as the control evaluates it); `None`
/// without a Fade in use.
fn fade_steps(brush: &BrushSettings) -> Option<u32> {
    use photocraft_paint::brush::Control;
    let sd = &brush.shape_dynamics;
    let tr = &brush.transfer;
    let size = (sd.enabled && !brush.pressure_size && sd.size.control == Control::Fade).then_some(sd.size.fade_steps);
    let opacity = (tr.enabled && !brush.pressure_opacity && tr.opacity.control == Control::Fade).then_some(tr.opacity.fade_steps);
    let flow = (tr.enabled && tr.flow.control == Control::Fade).then_some(tr.flow.fade_steps);
    [size, opacity, flow].into_iter().flatten().max().map(|n| n.max(1))
}

/// `pts`, each with the index of the pixel Brush's last dab at or before it, and with a point
/// added at each of those dabs between the input points up to the end of the brush's Fade: the
/// dabs are spaced as the pixel Brush spaces them
/// ([`photocraft_paint::dynamics::step_len_for`], so the spacing shrinks with a Size Fade), and a
/// Fade then ends where the pixel Brush's does, however far apart the input points are. With
/// Spacing off, a segment whose points carry times is stepped by stroke time as the pixel Brush
/// steps it (one dab per [`photocraft_paint::dynamics::SPEED_SPACING_MS`], at most one per
/// [`photocraft_paint::dynamics::MIN_SPEED_STEP`] px), and a segment without times by distance.
/// Without a Fade, every point is at step 0 (nothing reads it). The added points are bounded by
/// the Fade's steps and by the most dabs a stroke has; storage grows only as they are added.
fn with_fade_knots(brush: &BrushSettings, pts: &[StrokePoint]) -> Vec<(StrokePoint, u64)> {
    use photocraft_paint::dynamics::{MAX_STEPS_PER_STROKE, MIN_SPEED_STEP, SPEED_SPACING_MS, step_len_for};
    let Some(steps) = fade_steps(brush) else {
        return pts.iter().map(|q| (*q, 0)).collect();
    };
    let last = u64::from(steps).min(MAX_STEPS_PER_STROKE);
    let mut out = Vec::with_capacity(pts.len());
    let knot = |prev: &StrokePoint, q: &StrokePoint, t: f64| {
        let mut k = *prev;
        k.x = prev.x + (q.x - prev.x) * t;
        k.y = prev.y + (q.y - prev.y) * t;
        k.pressure = prev.pressure + (q.pressure - prev.pressure) * t as f32;
        k.tilt_x = prev.tilt_x + (q.tilt_x - prev.tilt_x) * t as f32;
        k.tilt_y = prev.tilt_y + (q.tilt_y - prev.tilt_y) * t as f32;
        k.wheel = prev.wheel + (q.wheel - prev.wheel) * t as f32;
        k.rotation = prev.rotation + (q.rotation - prev.rotation) * t as f32;
        k.time = prev.time + (q.time - prev.time) * t;
        k
    };
    // The last dab placed, the distance along the path to the input point before this one, where
    // the next dab by distance falls, and the stroke time since the last dab by time.
    let (mut step, mut along, mut next_at, mut speed_acc) = (0u64, 0.0f64, 0.0f64, 0.0f64);
    for (i, q) in pts.iter().enumerate() {
        match i.checked_sub(1).and_then(|j| pts.get(j)) {
            None => next_at = step_len_for(brush, q, 0),
            Some(prev) => {
                let len = (q.x - prev.x).hypot(q.y - prev.y);
                let dt = q.time - prev.time;
                if !brush.spacing_enabled && len > 1e-9 && dt > 0.0 && dt.is_finite() {
                    // Stepped by time: the distance schedule moves on with the path unchanged.
                    speed_acc += dt;
                    let max_n = (len / MIN_SPEED_STEP).ceil().max(1.0) as usize;
                    let mut n = 0;
                    while speed_acc >= SPEED_SPACING_MS && n < max_n && step < last {
                        speed_acc -= SPEED_SPACING_MS;
                        let k = knot(prev, q, ((dt - speed_acc) / dt).clamp(0.0, 1.0));
                        step += 1;
                        n += 1;
                        out.push((k, step));
                    }
                    if n == max_n {
                        speed_acc = speed_acc.rem_euclid(SPEED_SPACING_MS);
                    }
                    next_at += len;
                } else {
                    while step < last && len > 0.0 && next_at <= along + len {
                        let k = knot(prev, q, (next_at - along) / len);
                        step += 1;
                        out.push((k, step));
                        next_at += step_len_for(brush, &k, step);
                    }
                }
                along += len;
            }
        }
        out.push((*q, step));
    }
    out
}

/// `paint.stroke {fill: true}`: fill the region enclosed by `points` (their polygon) with the
/// brush's colour and opacity, its edge anti-aliased and softened by the brush hardness, instead of
/// stamping the outline. A closed gesture then paints a filled dab, not a ring (#3659).
fn fill_region(s: &mut Session, p: &Value, label: &str, brush: BrushSettings, pts: Vec<StrokePoint>) -> Result<Value> {
    if clear_mode(p) {
        // `clear` maps onto the eraser; a clear fill would erase the region the outline encloses,
        // which a selection + delete does deliberately (#3659). Reject before the eraser check so
        // the message names the real conflict.
        return Err(bad("paint.stroke", "\"fill\" cannot be combined with \"mode\":\"clear\"; select the enclosed region and delete it instead"));
    }
    if brush.erase {
        return Err(bad("paint.stroke", "\"fill\" does not support the Eraser"));
    }
    if pts.len() < 3 {
        return Err(bad("paint.stroke", "\"fill\" needs at least three points (a closed region)"));
    }
    let (id, mut brush, _zoom) = stroke_target(s, p, brush, false)?;
    // Indexed and Bitmap fill by Threshold, as their strokes do: full or nothing, hard-edged, and
    // the filled pixels kept in the table (black or white in Bitmap).
    let doc_threshold = threshold_mode(s, p);
    let threshold = doc_threshold.is_some() && threshold_indexed_bitmap(&mut brush);
    if threshold && doc_threshold == Some(photocraft_color::ColorMode::Bitmap) {
        brush.color = bitmap_threshold_color(s, brush.color);
    }
    // A hard brush (hardness 1) keeps the anti-aliased polygon edge; a soft one feathers it by half
    // the brush width, the way its tip fades.
    let feather_px = ((1.0 - brush.hardness.clamp(0.0, 1.0)) * brush.size * 0.5).max(0.0);
    // A fill makes no dabs, so Color Dynamics' per-dab grey (`target_color`) is applied to its one colour here.
    let (color, opacity, mode) = (brush.on_target(brush.color), brush.threshold_selection.unwrap_or(brush.opacity).clamp(0.0, 1.0), brush.mode);
    // A colour picked as CMYK fills with its inks in a CMYK target where it covers fully, as
    // Edit › Fill does (blend_color_mask blends partial coverage through the colour's RGB).
    let picked = brush.color_cmyk.filter(|(rgb, _)| *rgb == [color[0], color[1], color[2]]).map(|(_, inks)| inks);
    let cmyk = doc_cmyk_space(s);
    let dmg = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        s.edit(label, |doc, _| {
            let sel = doc.selection.clone();
            let canvas = doc.bounds();
            let table = if threshold { paint_color_table(doc, p) } else { None };
            let ink = crate::channel_cmds::is_spot_target(doc, p);
            let (stored, lock) = crate::channel_cmds::target_surface(doc, id, p)?;
            // The polygon's whole-pixel bounds, grown by the feather's reach (3σ) so a soft edge
            // fades out instead of being clipped.
            let (mut bx0, mut by0, mut bx1, mut by1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for sp in &pts {
                if !(sp.x.is_finite() && sp.y.is_finite()) {
                    return Err(bad("paint.stroke", "non-finite point in a fill"));
                }
                bx0 = bx0.min(sp.x);
                by0 = by0.min(sp.y);
                bx1 = bx1.max(sp.x);
                by1 = by1.max(sp.y);
            }
            let ix = |v: f64| v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
            let reach = photocraft_algo::paint::feather_coverage_reach(feather_px);
            let pad = i32::try_from(reach).unwrap_or(i32::MAX).saturating_add(2);
            let bounds = Rect::new(
                ix(bx0.floor()).saturating_sub(pad),
                ix(by0.floor()).saturating_sub(pad),
                ix(bx1.ceil()).saturating_add(pad),
                ix(by1.ceil()).saturating_add(pad),
            )
            .intersect(&canvas);
            if bounds.is_empty() {
                return Ok(Rect::new(0, 0, 0, 0));
            }
            let (w, h) = (bounds.width() as usize, bounds.height() as usize);
            // The coverage, its feathered copy (and the blur's scratch), the selection read and
            // the mask are each a buffer over the whole region, which can be the whole canvas:
            // reserve that peak first, so a region too big for memory is an error, not an abort.
            const FILL: &str = "filling a painted region";
            let peak = w.checked_mul(h).and_then(|n| n.checked_mul(5)).ok_or_else(|| crate::allocation::error(FILL, "requested size overflowed"))?;
            drop(crate::allocation::capacity::<f32>(peak, FILL)?);
            let xy: Vec<(f32, f32)> = pts.iter().map(|sp| (sp.x as f32, sp.y as f32)).collect();
            let mut cov = photocraft_algo::selection::polygon(&xy, bounds, true);
            if feather_px > 0.01 {
                cov = photocraft_algo::paint::feather_coverage(&cov, w, h, feather_px);
            }
            if threshold {
                for c in &mut cov {
                    *c = if *c >= 0.5 && opacity >= 0.5 { 1.0 } else { 0.0 };
                }
            }
            if let Some(sel) = sel.as_ref() {
                let sv = crate::allocation::read_region(sel, bounds, FILL)?;
                for (c, s) in cov.iter_mut().zip(&sv) {
                    let s = s.clamp(0.0, 1.0);
                    // Threshold: opacity × selection paints the pixel fully or not at all (#27097).
                    *c *= if !threshold {
                        s
                    } else if opacity * s >= 0.5 {
                        1.0
                    } else {
                        0.0
                    };
                }
            }
            let coverage = photocraft_algo::selection::mask_to_surface(&cov, bounds);
            let mut tone = ink.then(|| InkTone::within(stored, bounds)).transpose()?;
            let surf = tone.as_mut().map_or(&mut *stored, |t| &mut t.painted);
            let pre = table.as_ref().map(|_| surf.clone());
            crate::pixel_fill::blend_color_mask(surf, bounds, color, picked, &coverage, mode, if threshold { 1.0 } else { opacity }, lock)?;
            // A blend mode the fill keeps (Difference, Screen, …) can leave the table: snap what
            // changed afterwards, as a stroke does. Locked transparency keeps each pixel's alpha,
            // as Edit › Fill does, and picks its colour from the paintable entries only: the
            // transparent entry's stored RGB is not a paint colour.
            if let (Some(table), Some(pre)) = (&table, &pre) {
                let paintable: Vec<[u8; 3]> =
                    table.colors.iter().enumerate().filter(|(i, _)| table.transparent.is_none_or(|t| usize::from(t) != *i)).map(|(_, c)| *c).collect();
                if lock && !paintable.is_empty() {
                    let paintable = photocraft_doc::ColorTable { colors: paintable, transparent: None };
                    crate::pixel_fill::keep_in_color_table(&paintable, pre, surf, bounds, true);
                } else {
                    keep_in_color_table(table, pre, surf, bounds);
                }
            }
            if let Some(tone) = tone {
                tone.store(stored, bounds)?;
            }
            Ok(bounds)
        })
    })?;
    Ok(damage_json(s, dmg))
}

/// The session's offer of a finished live Brush, Eraser or Pencil stroke.
pub trait LiveStrokeExt {
    /// Offer a finished live stroke to the next command: a `paint.stroke` / `paint.pencil` whose
    /// params match it exactly takes its pixels instead of rendering the stroke again (its result
    /// then says `"fromLive": true`); any other command drops the offer. The command still runs
    /// through the normal dispatch, so authorization, the journal and history are unchanged.
    fn offer_live_stroke(&mut self, live: LiveStroke) -> Result<()>;
}

impl LiveStrokeExt for Session {
    fn offer_live_stroke(&mut self, live: LiveStroke) -> Result<()> {
        self.live_commit = Some(live.into_commit()?);
        Ok(())
    }
}

/// A `paint.stroke` rendered while it is drawn, onto a copy of the active document, so the canvas
/// shows the real dabs before the stroke commits. Committing the same params and points with
/// `"seed": live.seed` gives the same pixels.
pub struct LiveStroke {
    /// The active document with the stroke so far.
    pub doc: std::sync::Arc<photocraft_doc::Document>,
    /// Jitter seed to pass to `paint.stroke`.
    pub seed: u64,
    /// Whether Pencil Auto Erase chose the background at the start of this stroke.
    pub auto_erase_background: Option<bool>,
    cmd: String,
    renderer: StrokeRenderer,
    symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    mirrors: Vec<StrokeRenderer>,
    mirror_distinct: Vec<bool>,
    /// What the symmetric preview drew last, once a mirror differs from the stroke, and how many
    /// passes it merged (a mirror joining redraws every tile).
    union_live: Option<(photocraft_paint::UnionLive, usize)>,
    pre: Surface,
    /// The tone of the ink channel the stroke paints on (#28466), turned over as the stroke gets to it: it holds its own
    /// start instead of `pre`, and `doc` gets each change as ink.
    tone: Option<InkTone>,
    /// A step on the tone of this ink or of one in `plates` failed, so the tone may hold pixels that were never the channel's: the stroke refuses more
    /// points and its commit renders afresh.
    tone_failed: bool,
    colors: Option<crate::color_channels::ColorChannels>,
    sel: Option<Surface>,
    lock: bool,
    /// An erase (`erase` or `mode: "clear"`) of a locked Bitmap pixel layer: the preview keeps
    /// black and white only, as the commit does (`stroke_with`, #17702).
    bitmap_bw: bool,
    layer: Option<photocraft_doc::LayerId>,
    params: Value,
    /// Where the doc shows the stroke's end as finishing it would draw it (see `push`).
    tail: Rect,
    /// The document's CMYK profile the commit enters (`stroke_with`), so the preview shows the
    /// pixels a `paint.stroke` with `seed` will write.
    cmyk: Option<std::sync::Arc<photocraft_color::convert::CmykSpace>>,
    /// Every point rendered so far, in order.
    points: Vec<StrokePoint>,
    /// The document and revision the stroke started on.
    base: (photocraft_doc::DocId, u64),
    gradient_damage: Option<live_damage::Tracker>,
    initial_damage: Rect,
    /// The other inks of a stroke on every ink (#27178), each drawn by its own stroke and shown in `doc`.
    plates: Vec<(usize, LiveStroke)>,
}

pub use photocraft_engine_core::LiveCommit;

impl LiveStroke {
    /// Start from `paint.stroke` params; their `points` are rendered.
    pub fn begin(s: &Session, p: &Value) -> Result<Self> {
        Self::begin_with(s, "paint.stroke", p)
    }

    /// Start a live stroke of `cmd`: `paint.stroke` (the Brush and Eraser) or `paint.pencil`.
    /// Committing `cmd` with the same params and `"seed": live.seed` gives the same pixels.
    pub fn begin_with(s: &Session, cmd: &str, p: &Value) -> Result<Self> {
        let mut live = Self::begin_plate(s, cmd, p)?;
        live.plates = Self::other_plates(s, cmd, &live.params, live.seed)?;
        live.show_plates();
        Ok(live)
    }

    /// The stroke on the target of `p` alone, one ink while every ink is targeted.
    fn begin_plate(s: &Session, cmd: &str, p: &Value) -> Result<Self> {
        let captured = crate::channel_cmds::inject_target(s, cmd, p.clone());
        let p = &captured;
        crate::cmd::has_paintable_or_ink_erase(s).map_err(EngineError::Other)?;
        let pts = parse_points(p, cmd)?;
        let pencil = match cmd {
            "paint.stroke" => false,
            "paint.pencil" => true,
            other => return Err(bad(other, "live strokes are `paint.stroke` or `paint.pencil`")),
        };
        let brush = if pencil { pencil_brush(s, p)? } else { mask_gray_in_doc(s, p, with_brush_blend_mode(s, resolve_brush(s, p, cmd)?, p)) };
        let (seed, fg) = (brush.seed, brush.on_target(brush.color));
        let auto_erase_bg = auto_erase_background_color(s, p, &brush)?;
        // An Eraser stroke on a Multichannel document's inks has no layer to preview on; it is drawn on release.
        if ink_erase_grey(s, p, &brush, s.tools.background)?.is_some() {
            return Err(EngineError::Other("an Eraser stroke in a Multichannel document has no live preview".into()));
        }
        let (layer, mut brush, zoom) = stroke_target(s, p, brush, false)?;
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let base = (st.doc.id, st.revision);
        let mut doc = (*st.doc).clone();
        let sel = doc.selection.clone();
        let table = paint_color_table(&doc, p);
        let is_bitmap_pixels = doc.mode == photocraft_color::ColorMode::Bitmap && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
        let bitmap_erase =
            brush.erase && doc.mode == photocraft_color::ColorMode::Bitmap && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
        let bitmap_eraser = is_bitmap_eraser(&doc, p, &brush);
        let canvas = doc.bounds();
        let mode = doc.mode;
        let paints_locked = paints_locked_index(cmd, &brush, &doc, layer, table.as_ref());
        let ink = crate::channel_cmds::is_spot_target(&doc, p);
        let (surf, lock) = crate::channel_cmds::target_surface(&mut doc, layer, p)?;
        let lock = lock && !paints_locked;
        let clip = paintable_area(canvas, surf);
        // `push` turns the tiles over that the stroke gets to.
        let mut tone = ink.then(|| InkTone::lazy(surf)).transpose()?;
        if let (Some(tone), true, Some(start)) = (&mut tone, pencil && flag(p, "autoErase", false), pts.first()) {
            tone.reach([start_pixel(start)])?;
        }
        let surf = tone.as_mut().map_or(surf, |t| &mut t.painted);
        if bitmap_eraser {
            brush.aliased = true;
        }
        let bg = if bitmap_erase { bitmap_erase_bg(s, s.tools.background) } else { stroke_background(s, p, &brush, s.tools.background) };
        let bg_inks = s.tools.picked_role_cmyk(1);
        let bg_lab = if pencil { pencil_picked_lab(s, p, 1)? } else { None };
        if !pencil && threshold_mode(s, p).is_some() {
            threshold_indexed_bitmap(&mut brush);
        }
        if pencil && pencil_opacity_is_switch(s, p, brush.mode) {
            // The preview is a 50 % switch too, like the commit (#17557).
            brush.threshold_opacity = true;
        }
        let bitmap_fg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, fg));
        let bitmap_bg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, bg));
        let bitmap_raw_bg = is_bitmap_pixels.then(|| bitmap_threshold_color(s, s.tools.background));
        if let Some(c) = bitmap_fg {
            brush.color = c;
        }
        threshold_indexed_erase(mode, table.as_ref(), lock, &mut brush);
        erase_locked(&mut brush, lock, bitmap_bg.unwrap_or(bg), bg_inks);
        let cmyk = doc_cmyk_space(s);
        let auto_erase_background = if pencil && flag(p, "autoErase", false) {
            let fg = bitmap_fg.unwrap_or_else(|| table.as_ref().map_or(fg, |t| table_color(t, fg)));
            let colors = auto_erase_components(s, p)?;
            let bg = AutoEraseBackground { color: bitmap_raw_bg.unwrap_or(auto_erase_bg), inks: bg_inks, lab: bg_lab };
            let background = p.get("autoEraseBackground").and_then(Value::as_bool);
            // The foreground is probed in the inks the commit stores, those of the document's own profile.
            Some(photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
                apply_auto_erase(&mut brush, (surf, sel.is_some()), pts.first(), fg, colors, bg, background)
            }))
        } else {
            None
        };
        let symmetry = s.active().and_then(|st| st.symmetry.clone());
        let renderer =
            StrokeRenderer::new(&brush, Some(surf.format()), zoom).with_brush_clear(clear_mode(p)).with_clip(clip).with_bitmap_threshold(bitmap_eraser);
        let renderer = if symmetry.is_some() { renderer.with_geometric_sampled_anchor() } else { renderer };
        let mirrors: Vec<_> = (0..symmetry.as_ref().map_or(0, |s| s.mirror_count()))
            .map(|_| {
                StrokeRenderer::new(&brush, Some(surf.format()), zoom)
                    .with_brush_clear(clear_mode(p))
                    .with_geometric_sampled_anchor()
                    .with_clip(clip)
                    .with_bitmap_threshold(bitmap_eraser)
            })
            .collect();
        let mirror_distinct = vec![false; mirrors.len()];
        let pre = surf.clone();
        let gradient_damage = live_damage::Tracker::new(&doc, layer);
        let mut live = Self {
            doc: std::sync::Arc::new(doc),
            seed,
            auto_erase_background,
            cmd: cmd.into(),
            renderer,
            symmetry,
            mirrors,
            mirror_distinct,
            union_live: None,
            pre,
            tone,
            tone_failed: false,
            colors: crate::color_channels::stroke_target(s, p)?,
            sel,
            lock,
            bitmap_bw: bitmap_erase && lock,
            layer,
            params: p.clone(),
            tail: Rect::EMPTY,
            cmyk,
            points: Vec::new(),
            base,
            gradient_damage,
            initial_damage: Rect::EMPTY,
            plates: Vec::new(),
        };
        live.initial_damage = live.push(&pts)?;
        Ok(live)
    }

    /// The strokes the commit's fan-out paints on the inks after the first one (#27178); none for any other target.
    fn other_plates(s: &Session, cmd: &str, p: &Value, seed: u64) -> Result<Vec<(usize, Self)>> {
        let Some(st) = s.active().filter(|_| paints_every_ink(s, p)) else { return Ok(Vec::new()) };
        let first = crate::channel_cmds::target_of(p);
        let inks = st.doc.channels.iter().enumerate().filter(|(i, c)| c.spot.is_some() && crate::channel_cmds::Target::Alpha(*i) != first);
        inks.map(|(i, _)| {
            let mut plate = p.clone();
            plate["target"] = json!({ "channel": i });
            plate["seed"] = json!(seed);
            Ok((i, Self::begin_plate(s, cmd, &plate)?))
        })
        .collect()
    }

    /// Put the other plates' inks into the document the canvas shows.
    fn show_plates(&mut self) {
        if self.plates.is_empty() {
            return;
        }
        let doc = std::sync::Arc::make_mut(&mut self.doc);
        for (i, plate) in &self.plates {
            if let (Some(shown), Some(drawn)) = (doc.channels.get_mut(*i), plate.doc.channels.get(*i)) {
                shown.surface = drawn.surface.clone();
            }
        }
    }

    /// The stroke as its commit would take it over (see [`LiveCommit`]).
    pub fn into_commit(mut self) -> Result<LiveCommit> {
        self.check_tone()?;
        let bounds = self.bounds();
        let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.layer, &self.params)?;
        Ok(LiveCommit {
            mixer: None,
            cmd: self.cmd,
            base: self.base,
            params: self.params,
            seed: Some(self.seed),
            points: self.points,
            surface: surf.clone(),
            bounds,
        })
    }

    /// An error once a step on the ink's tone failed.
    fn check_tone(&self) -> Result<()> {
        if self.tone_failed { Err(EngineError::Other("the live stroke on the ink channel failed; paint it again".into())) } else { Ok(()) }
    }

    /// Everything the stroke has touched so far.
    pub fn bounds(&self) -> Rect {
        let bounds = self.renderer.bounds().union(&self.tail);
        self.mirrors.iter().zip(&self.mirror_distinct).filter(|(_, distinct)| **distinct).fold(bounds, |b, (r, _)| b.union(&r.bounds()))
    }

    /// Composite damage of the points rendered by begin, including a changed gradient frame.
    /// Kept separate from bounds(), which describes the painted pixels taken by the commit.
    pub fn initial_damage(&self) -> Rect {
        self.initial_damage
    }

    /// `(brush, pointer)` document positions while smoothing holds the brush back from the
    /// pointer: the canvas draws a line between them.
    pub fn smoothing_string(&self) -> Option<([f64; 2], [f64; 2])> {
        self.renderer.smoothing_string()
    }

    /// Pulled String Mode's brush end and string length, in document units: the canvas rings the brush end with it.
    pub fn pulled_string(&self) -> Option<([f64; 2], f64)> {
        self.renderer.pulled_string()
    }

    /// Does the stroke change with time while the pointer is held still (airbrush Build-up, or
    /// smoothing still catching up)? See `photocraft_paint::dynamics::DabGenerator::wants_time`.
    pub fn wants_time(&self) -> bool {
        self.renderer.wants_time()
    }

    /// Render more points; returns the rectangle that changed. The doc shows the stroke as
    /// committing it now would: with smoothing, the brush lags behind the pointer and catches up
    /// when the stroke ends, so that catch-up tail is drawn too (and redrawn on every step), and
    /// nothing new appears on release.
    /// Invalid coordinates reject the whole batch without changing the preview.
    pub fn push(&mut self, pts: &[StrokePoint]) -> Result<Rect> {
        check_coords(pts, &self.cmd)?;
        self.check_tone()?;
        self.points.extend_from_slice(pts);
        // Until this step went through on every ink; the end of it clears this.
        self.tone_failed = self.tone.is_some();
        let generation = photocraft_raster::spill::read_error_generation();
        let cmyk = self.cmyk.clone();
        let mut dmg = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || -> Result<Rect> {
            self.renderer.push(pts);
            if let Some(symmetry) = &self.symmetry {
                for ((mirror, distinct), reflected) in self.mirrors.iter_mut().zip(&mut self.mirror_distinct).zip(symmetry.reflected_passes(pts)) {
                    *distinct |= crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(pts, &reflected);
                    mirror.push(&reflected);
                }
            }
            if let Some(tone) = &mut self.tone {
                let mirrored = self.mirror_distinct.iter().any(|d| *d);
                // A symmetric preview redraws every tile when a pass joins it.
                let passes = 1 + self.mirror_distinct.iter().filter(|d| **d).count();
                let all = mirrored && self.union_live.as_ref().is_none_or(|(_, merged)| *merged != passes);
                let mirrors = self.mirrors.iter().zip(&self.mirror_distinct).filter(|(_, d)| **d).map(|(r, _)| r);
                for pass in std::iter::once(&self.renderer).chain(mirrors) {
                    tone.reach(pass.next_reach(all))?;
                }
            }
            let (pre, surf) = match &mut self.tone {
                Some(tone) => tone.split(),
                None => (&self.pre, crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.layer, &self.params)?.0),
            };
            if self.mirror_distinct.iter().any(|d| *d) {
                // The stroke and its distinct mirrors composite as one stroke, as the commit
                // merges them; only the tiles that changed are redrawn.
                let old = self.tail;
                let passes = 1 + self.mirror_distinct.iter().filter(|d| **d).count();
                let (mut live, full, mut dmg) = match self.union_live.take() {
                    Some((live, merged)) => (live, merged != passes, Rect::EMPTY),
                    None => {
                        // Leaving the single-pass preview: take its smoothing tail back first.
                        if !old.is_empty() {
                            surf.write_region(old, &pre.read_region(old));
                        }
                        (photocraft_paint::UnionLive::default(), true, old)
                    }
                };
                let mut renderers: Vec<&mut StrokeRenderer> = std::iter::once(&mut self.renderer)
                    .chain(self.mirrors.iter_mut().zip(&self.mirror_distinct).filter(|(_, d)| **d).map(|(r, _)| r))
                    .collect();
                dmg = dmg.union(&StrokeRenderer::composite_union_live(&mut renderers, &mut live, full, pre, surf, self.sel.as_ref(), self.lock));
                self.tail = old.union(&live.bounds());
                self.union_live = Some((live, passes));
                if let Some(colors) = self.colors {
                    crate::color_channels::restrict_region(pre, surf, colors, dmg)?;
                }
                return Ok(dmg);
            }
            let old = std::mem::replace(&mut self.tail, Rect::EMPTY);
            let (dmg, tail) = self.renderer.composite_live(old, pre, surf, self.sel.as_ref(), self.lock);
            self.tail = tail;
            if let Some(colors) = self.colors {
                crate::color_channels::restrict_region(pre, surf, colors, dmg)?;
            }
            Ok(dmg)
        })?;
        if let Some(tone) = &self.tone {
            tone.check_read(dmg, generation)?;
            let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.layer, &self.params)?;
            tone.store(surf, dmg)?;
        }
        // The preview shows the pixels the commit keeps (see `stroke_with`).
        let table = paint_color_table(&self.doc, &self.params).or_else(|| self.bitmap_bw.then(bitmap_bw_table));
        if let Some(table) = table {
            let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.layer, &self.params)?;
            keep_in_color_table(&table, &self.pre, surf, dmg);
        }
        if let Some(tracker) = &mut self.gradient_damage {
            dmg = dmg.union(&tracker.damage(&self.doc, dmg));
        }
        for (_, plate) in &mut self.plates {
            dmg = dmg.union(&plate.push(pts)?);
        }
        self.show_plates();
        self.tone_failed = false;
        Ok(dmg)
    }
}

fn pencil(s: &mut Session, p: &Value) -> Result<Value> {
    with_joint_alpha(s, p, pencil_on_target)
}

fn pencil_on_target(s: &mut Session, p: &Value) -> Result<Value> {
    let pts = parse_points(p, "paint.pencil")?;
    let mut brush = pencil_brush(s, p)?;
    // #17557: in Indexed Color and Bitmap documents the Pencil's Opacity is a 50 % switch.
    if pencil_opacity_is_switch(s, p, brush.mode) {
        brush.threshold_opacity = true;
    }
    let label = if brush.erase && !clear_mode(p) { "Eraser" } else { "Pencil" };
    stroke_with(s, "paint.pencil", p, label, brush, pts, flag(p, "autoErase", false))
}

/// The Pencil's Opacity is a 50 % switch (#17557) when the stroke paints a document's pixels in
/// Indexed Color or Bitmap mode (not a mask or channel). `mode` is the stroke's resolved blend
/// mode (the command's `mode` or the tool's own); the cases #17557 did not measure keep today's
/// blended opacity: Dissolve, and Darken and Lighten in Bitmap.
fn pencil_opacity_is_switch(s: &Session, p: &Value, mode: photocraft_color::BlendMode) -> bool {
    use photocraft_color::{BlendMode, ColorMode};
    let doc_mode = s.active().map(|st| st.doc.mode);
    let unmeasured = match mode {
        BlendMode::Dissolve => true,
        BlendMode::Darken | BlendMode::Lighten => doc_mode == Some(ColorMode::Bitmap),
        _ => false,
    };
    !unmeasured
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && crate::color_channels::target(s, p).is_ok_and(|c| c.is_none())
        && matches!(doc_mode, Some(ColorMode::Indexed | ColorMode::Bitmap))
}

fn pct(p: &Value, k: &str, d: f32) -> f32 {
    num(p, k).unwrap_or(d).clamp(0.0, 100.0) / 100.0
}

/// The lowest Load and Flow of the Mixer Brush: 1 %, as the reference application's options bar holds them (#11951).
const MIN_MIXER_FRACTION: f32 = 0.01;

pub(in crate::cmd) mod live_damage;
pub mod mixer_live;
fn mixer_brush(s: &mut Session, p: &Value) -> Result<Value> {
    mixer_live::run(s, p)
}

/// `brush.mixer.load`: Load Brush fills the Mixer Brush's reservoir with the color. The next stroke
/// keeps that paint unless a different foreground is chosen first. Returns the paint the brush now
/// carries.
fn mixer_load(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.mixer.load";
    let paint = match p.get("color").filter(|v| !v.is_null()) {
        None => Some(s.tools.foreground),
        Some(Value::String(h)) => crate::commands::parse_hex(h),
        Some(Value::Array(a)) => {
            let c: Option<Vec<f32>> = a.iter().map(|x| x.as_f64().filter(|x| (0.0..=1.0).contains(x)).map(|x| x as f32)).collect();
            match c.as_deref() {
                Some(&[r, g, b]) => Some([r, g, b, 1.0]),
                Some(&[r, g, b, a]) => Some([r, g, b, a]),
                _ => None,
            }
        }
        Some(_) => None,
    };
    let paint = paint.ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b, a?] in 0..1"))?;
    s.tools.mixer.load(paint);
    s.tools.mixer.color = Some(s.tools.foreground);
    Ok(serde_json::to_value(&s.tools.mixer).unwrap_or_default())
}

/// `brush.mixer.clean`: Clean Brush empties the Mixer Brush. The next strokes start empty, also
/// with Load the brush after each stroke on (#15327), until a different color is chosen, Load
/// Brush runs or the canvas is sampled. Returns the paint the brush now carries.
fn mixer_clean(s: &mut Session, _: &Value) -> Result<Value> {
    s.tools.mixer.clean_brush();
    s.tools.mixer.color = Some(s.tools.foreground);
    Ok(serde_json::to_value(&s.tools.mixer).unwrap_or_default())
}

/// A Mixer Brush toggle command: its id and the setting it flips.
type MixerToggle = (&'static str, fn(&mut photocraft_paint::mixer::MixerSettings) -> &mut bool);

/// The Mixer Brush's options-bar switches the toggle commands flip (#11959): (command id, field).
const MIXER_TOGGLES: [MixerToggle; 3] = [
    ("brush.mixer.autoLoad", |m| &mut m.load_after_stroke),
    ("brush.mixer.autoClean", |m| &mut m.clean_after_stroke),
    ("brush.mixer.sampleAllLayers", |m| &mut m.sample_all_layers),
];

/// `brush.mixer.autoLoad`, `brush.mixer.autoClean` and `brush.mixer.sampleAllLayers`: flip the
/// Mixer Brush's Load the brush after each stroke, Clean the brush after each stroke or Sample All
/// Layers (`on` sets it instead), so Keyboard Shortcuts can give them a key. Returns the new value.
fn mixer_toggle(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let field = MIXER_TOGGLES.iter().find(|(id, _)| *id == cmd).map(|(_, f)| *f).ok_or_else(|| bad(cmd, "unknown Mixer Brush switch"))?;
    let on = match p.get("on").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "`on` must be true or false"))?),
    };
    let value = field(&mut s.tools.brush.mixer);
    *value = on.unwrap_or(!*value);
    let on = *value;
    // Saved like any other brush change (the last-brush persistence watches the revision).
    s.tools.brush_changed();
    Ok(json!({ "on": on }))
}

/// `paint.mixerLoad`: ⌥-click with the Mixer Brush loads the reservoir from the canvas colour at
/// (`x`, `y`) (Photoshop's Current Brush Load), from the layers Sample All Layers names. The
/// foreground colour is left alone. Over transparency or off the canvas nothing is loaded.
fn mixer_load_pixel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "paint.mixerLoad";
    let coord = |k: &str| {
        let v = p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
        v.ok_or_else(|| bad(cmd, format!("`{k}` must be a finite number (document pixels)")))
    };
    let (x, y) = (coord("x")?, coord("y")?);
    let size = crate::sample_cmds::size_param(cmd, p)?;
    let which = if flag(p, "sampleAllLayers", s.tools.brush.mixer.sample_all_layers) {
        crate::sample_cmds::SampleLayers::All
    } else {
        crate::sample_cmds::SampleLayers::Current
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let [r, g, b, a] = crate::sample_cmds::sample_color(&d.doc, d.active_layer, x, y, size, which);
    if a.is_nan() || a <= 0.0 {
        return Ok(json!({"loaded": false}));
    }
    let foreground = s.tools.foreground;
    s.tools.mixer.load_sampled([r, g, b, 1.0], foreground);
    Ok(json!({"loaded": true, "color": [r, g, b, 1.0]}))
}

/// Why `paint.colorReplacement` refuses `doc`'s colour mode or depth, in the reference application's
/// words (#11923); the canvas press shows the same text in an alert (#27160). 32-bit Grayscale, CMYK
/// and Lab, Multichannel and Duotone weren't measured and keep painting.
pub fn color_replacement_mode_refusal(doc: &photocraft_doc::Document) -> Option<&'static str> {
    use photocraft_color::{ColorMode, SampleType};
    match (doc.mode, doc.depth) {
        (ColorMode::Indexed, _) => {
            Some("Could not use the Color Replacement tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).")
        }
        (ColorMode::Bitmap, _) | (ColorMode::Grayscale, SampleType::U8 | SampleType::U16) => {
            Some(photocraft_engine_core::hidden_target::COLOR_REPLACEMENT_MASK)
        }
        (ColorMode::Rgb, SampleType::F32) => Some(
            "Could not use the Color Replacement tool because it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).",
        ),
        _ => None,
    }
}

/// `paint.colorReplacement`'s stroke and settings. The replacement colour is the brush colour
/// (the foreground unless `color` says otherwise). It paints layer pixels only: a mask, alpha
/// channel or Quick Mask `target` is refused rather than recolouring the layer instead.
fn color_replacement_setup(s: &Session, p: &Value) -> Result<(Stroke, ReplaceSettings, photocraft_doc::LayerId)> {
    let cmd = "paint.colorReplacement";
    // A mask, adjustment layer, group mask or channel target is refused first, with the
    // reference application's words (#17782), as are some but not all colour channels (#17783).
    if let Some(why) = photocraft_engine_core::hidden_target::color_replacement_target(s, p) {
        return Err(EngineError::Other(why.into()));
    }
    // The live stroke runs this setup too, so it previews nothing in a refused mode.
    if let Some(why) = s.active().and_then(|st| color_replacement_mode_refusal(&st.doc)) {
        return Err(EngineError::Other(why.into()));
    }
    if let Some(t) = p.get("target").filter(|t| t.as_str() != Some("pixels"))
        && crate::color_channels::explicit(p, s.active().map_or(0, |st| crate::channel_cmds::color_count(&st.doc)))?.is_none()
    {
        return Err(bad(cmd, format!("Color Replacement paints layer pixels only (`target` {t} is not \"pixels\")")));
    }
    let pts = parse_points(p, cmd)?;
    let brush = resolve_brush(s, p, cmd)?;
    fn parse<T: serde::de::DeserializeOwned>(p: &Value, cmd: &str, k: &str) -> Result<Option<T>> {
        p.get(k).cloned().map(serde_json::from_value).transpose().map_err(|e| bad(cmd, format!("`{k}`: {e}")))
    }
    let rs = ReplaceSettings {
        mode: parse(p, cmd, "mode")?.unwrap_or(ReplaceMode::Color),
        sampling: parse(p, cmd, "sampling")?.unwrap_or(Sampling::Continuous),
        limits: parse(p, cmd, "limits")?.unwrap_or(Limits::Contiguous),
        // 1..100 %, as the reference's field takes it: 0 and below run as 1 (#11930).
        tolerance: pct(p, "tolerance", 30.0).max(0.01),
        // The popup's "Tolerance:" control (#17786): `penPressure` scales it by each dab's pressure.
        tolerance_control: parse(p, cmd, "toleranceControl")?.unwrap_or(ToleranceControl::Off),
        anti_alias: flag(p, "antiAlias", true),
        color: brush.color,
        // The inks the foreground was picked as, when it was picked as CMYK (the same pair a Brush
        // stroke carries, `BrushSettings::color_cmyk`): in a CMYK document the Color blend works on
        // those channels (#11918).
        color_inks: brush.color_cmyk.map(|(_, inks)| inks),
        background: s.tools.background,
    };
    let id = layer_id(s, p)?;
    let stroke = Stroke { brush, points: pts };
    // The working copy is dense over the stroke's bounds (#8666).
    crate::retouch_cmds::reject_huge_stroke(cmd, &stroke)?;
    // The full rendered dab rectangle is read, which the point estimate undercounts.
    crate::retouch_cmds::reject_huge_area(cmd, photocraft_paint::retouch::color_replacement_area(&stroke), crate::retouch_cmds::MAX_STROKE_PIXELS)?;
    Ok((stroke, rs, id))
}

/// The History state (and recorded step) name of a Color Replacement edit.
pub const COLOR_REPLACEMENT_STEP: &str = "Color Replacement Tool";

fn color_replacement(s: &mut Session, p: &Value) -> Result<Value> {
    let (stroke, rs, id) = color_replacement_setup(s, p)?;
    let cmyk = doc_cmyk_space(s);
    // The reference application names every click, stroke and Shift+click segment "Color
    // Replacement Tool" (#11933); the command's label is the same, so recorded actions match.
    // The dab's colour conversions run in the document's own CMYK space, as a Brush stroke's do (#11918).
    let dmg = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        s.edit(COLOR_REPLACEMENT_STEP, |doc, _| {
            let sel = doc.selection.clone();
            let lock = doc.effective_locks(id).transparency;
            let surf = paint_surface(doc, id, &json!({}))?;
            apply_color_replacement(surf, &stroke, &rs, sel.as_ref(), lock).map_err(|e| bad("paint.colorReplacement", e.to_string()))
        })
    })?;
    Ok(damage_json(s, dmg))
}

/// A `paint.colorReplacement` stroke shown while it is drawn: the same params, and the same
/// recolouring per dab as the commit, so the preview at the last point is the committed result.
pub fn live_color_replacement(s: &Session, p: &Value) -> Result<crate::retouch_cmds::LiveDab> {
    let (mut stroke, rs, id) = color_replacement_setup(s, p)?;
    let cmyk = doc_cmyk_space(s);
    let selection = s.active().and_then(|st| st.doc.selection.clone());
    // The same Anti-alias gate as the commit: only the Anti-alias-off branch of the effect reads a
    // footprint's modulation map (#13160), so only that preview pays the second rasterising pass.
    let keep_mods = !rs.anti_alias;
    // The flag decides how each footprint is rasterised, per dab, so with Anti-alias off the
    // starting points go in only after it is set: `with_effect` renders the points it is given, as
    // `live_background_eraser` arranges for its transparency lock.
    let first = if keep_mods { std::mem::take(&mut stroke.points) } else { Vec::new() };
    // The same CMYK space as the commit, so the preview's dabs recolour the same device colours.
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        let live = crate::retouch_cmds::LiveDab::with_effect(s, "paint.colorReplacement", p, stroke, Some(id), 0, |pre| {
            Box::new(color_replacement_effect(pre.clone(), rs, selection))
        })?;
        let live = if keep_mods {
            let mut live = live.with_footprint_mods();
            live.push(&first)?;
            live
        } else {
            live
        };
        Ok::<_, EngineError>(live)
    })?
    .with_tail_preview()
}

fn brush_json(b: &BrushSettings) -> Value {
    serde_json::to_value(b).unwrap_or(Value::Null)
}

fn presets_list(s: &mut Session, p: &Value) -> Result<Value> {
    let full = flag(p, "full", false);
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    Ok(json!({
        "presets": s.tools.presets.iter().map(|pr| {
            let earlier = seen.entry(pr.name.to_ascii_lowercase()).or_default();
            let occurrence = *earlier;
            *earlier += 1;
            let mut v = json!({
                "name": pr.name,
                "occurrence": occurrence,
                "group": pr.group,
                "builtin": pr.builtin,
                "size": pr.brush.size,
                "hardness": pr.brush.hardness,
                "tip": match &*pr.brush.tip { TipShape::Round => "round", TipShape::Sampled(_) | TipShape::Stored(_) => "sampled" },
            });
            if let Some(pattern) = &pr.captures.pattern {
                v["pattern"] = json!(pattern);
            }
            if let Some(mode) = pr.captures.eraser_mode.filter(|_| pr.captures.tool_settings) {
                v["eraserMode"] = json!(mode.name());
            }
            if full {
                // Full settings embed the bitmaps: load stored tips (a tip that can't be loaded
                // stays a reference to the store).
                let mut b = pr.brush.clone();
                let _ = s.load_brush_tips(&mut b);
                v["brush"] = brush_json(&b);
            }
            v
        }).collect::<Vec<_>>()
    }))
}

/// The `name` param as given, spaces around it included (#28232). A missing or blank one is refused.
fn name_param<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).ok_or_else(|| bad(cmd, "missing `name`"))
}

/// Replace the first preset of that name, or append it at the end of the list.
fn upsert(s: &mut Session, preset: BrushPreset) {
    match std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().find(|x| x.name.eq_ignore_ascii_case(&preset.name)) {
        Some(x) => *x = preset,
        None => std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset),
    }
    s.brush_presets_changed();
}

/// The library pattern `pattern` names, by id or name, for a preset to keep. A document's own pattern is refused: the
/// preset outlives the document.
fn library_pattern_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<String>> {
    let Some(value) = p.get("pattern").filter(|v| !v.is_null()) else { return Ok(None) };
    let key = value.as_str().filter(|k| !k.is_empty()).ok_or_else(|| bad(cmd, "`pattern` must be the id or name of a library pattern"))?;
    let found = photocraft_doc::pattern::find(&s.patterns.items, key, key);
    found.map(|pattern| Some(pattern.id.clone())).ok_or_else(|| bad(cmd, format!("no pattern \"{key}\" in the library (see pattern.list)")))
}

/// The Eraser mode a preset is to keep. Block is refused: that mode has no brush to make a preset of.
fn eraser_mode_param(p: &Value, cmd: &str) -> Result<Option<PresetEraserMode>> {
    let Some(value) = p.get("eraserMode").filter(|v| !v.is_null()) else { return Ok(None) };
    let mode = value.as_str().and_then(PresetEraserMode::from_name);
    mode.map(Some).ok_or_else(|| bad(cmd, "`eraserMode` must be \"brush\" or \"pencil\""))
}

fn presets_save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.save";
    let name = name_param(p, cmd)?.to_string();
    // Checked before anything is stored: read as false, a wrong type would replace a preset.
    let new_preset = match p.get("newPreset").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`newPreset` must be true or false"))?,
    };
    let mut brush = match p.get("brush").filter(|v| v.is_object()) {
        Some(patch) => merge_brush(&s.tools.brush, patch, cmd)?,
        None => (*s.tools.brush).clone(),
    };
    // A preset is a brush that `tools.setBrush` will load later: refuse what it would refuse, before anything is stored.
    validate_brush(&brush, cmd)?;
    // The New Brush Preset dialog's boxes; without them the preset captures what it always did.
    let tool_settings = flag(p, "toolSettings", true);
    let captures = PresetCaptures {
        size: flag(p, "captureSize", true),
        tool_settings,
        color: flag(p, "color", false),
        pattern: library_pattern_param(s, p, cmd)?,
        // The mode is one of the tool settings: without them the preset leaves it alone.
        eraser_mode: eraser_mode_param(p, cmd)?.filter(|_| tool_settings),
    };
    if captures.color {
        brush.color = s.tools.foreground;
    }
    let preset = BrushPreset { name: name.clone(), brush, builtin: false, group: String::new(), folder: Vec::new(), captures };
    let occurrence = if new_preset {
        // Added after the presets that have its name already, which stay as they are (#28233).
        let same_name = s.tools.presets.iter().filter(|x| x.name.eq_ignore_ascii_case(&name)).count();
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
        s.brush_presets_changed();
        same_name
    } else {
        upsert(s, preset);
        0
    };
    // The saved brush is the current brush now (Photoshop selects the brush it just saved). When the save
    // named the tool's own sampled tip (a `tipName` in the patch), the tool's brush keeps that name too:
    // `brush.presets.update` saves the tool's brush over the preset and must not clear the name.
    let tool = &s.tools.brush;
    let saved_name = s.tools.presets.iter().filter(|x| x.name.eq_ignore_ascii_case(&name)).nth(occurrence).and_then(|x| {
        let b = &x.brush;
        let named = b.tip_name.as_deref().is_some_and(|n| !n.trim().is_empty());
        let unnamed_here = tool.tip_name.as_deref().is_none_or(|n| n.trim().is_empty());
        (named && unnamed_here && !matches!(*b.tip, TipShape::Round) && b.tip == tool.tip).then(|| b.tip_name.clone())
    });
    if let Some(tip_name) = saved_name {
        s.tools.brush.tip_name = tip_name;
    }
    s.tools.current_preset = Some(name.clone());
    s.tools.current_preset_occurrence = occurrence;
    s.tools.pending_preset_entry = None;
    s.tools.brush_changed();
    Ok(json!({ "name": name, "count": s.tools.presets.len() }))
}

fn presets_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.delete";
    let i = addressed(s, p, "name", "occurrence", cmd)?;
    preserve_selection(s, |s| {
        std::sync::Arc::make_mut(&mut *s.tools.presets).remove(i);
        forget_deleted_preset(s);
    });
    Ok(json!({ "count": s.tools.presets.len() }))
}

/// Overwrite an existing preset with the current brush (or the current brush plus a `brush`
/// patch), in place: no new preset, the position, name and group stay. The preset defaults to the
/// one the current brush was picked from. A built-in that is updated becomes the user's preset
/// (built-ins regenerate with their factory settings). `toolSettings` sets whether picking the
/// preset brings back its mode, opacity, flow and pressure buttons; without it the preset keeps
/// its capture, which the result reports (#20093).
fn presets_update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.update";
    let explicit_name = p.get("name").filter(|v| !v.is_null()).is_some();
    if !explicit_name && s.tools.current_preset.is_some() && s.tools.pending_preset_entry.is_some() {
        return Err(bad(cmd, "the selected brush preset has not finished loading"));
    }
    let (name, occurrence) = match explicit_name {
        true => {
            let i = addressed(s, p, "name", "occurrence", cmd)?;
            (s.tools.presets[i].name.clone(), occurrence_of(&s.tools.presets, i))
        }
        false => {
            let name = s.tools.current_preset.clone().ok_or_else(|| bad(cmd, "the current brush was not picked from a preset"))?;
            (name, s.tools.current_preset_occurrence)
        }
    };
    // Checked before the preset is touched, so a wrong type changes nothing.
    let tool_settings = match p.get("toolSettings").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "`toolSettings` must be true or false"))?),
    };
    let brush = match p.get("brush").filter(|v| v.is_object()) {
        Some(patch) => merge_brush(&s.tools.brush, patch, cmd)?,
        None => (*s.tools.brush).clone(),
    };
    validate_brush(&brush, cmd)?;
    if !explicit_name && p.get("occurrence").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`occurrence` needs `name`: without a name the current preset is updated"));
    }
    let previous_entry = s.tools.remembered_preset_entry();
    let pr = std::sync::Arc::make_mut(&mut *s.tools.presets)
        .iter_mut()
        .filter(|x| x.name.eq_ignore_ascii_case(&name))
        .nth(occurrence)
        .ok_or_else(|| bad(cmd, format!("no brush preset named `{name}`")))?;
    pr.brush = brush;
    pr.builtin = false;
    pr.captures.tool_settings = tool_settings.unwrap_or(pr.captures.tool_settings);
    let (name, group, tool_settings) = (pr.name.clone(), pr.group.clone(), pr.captures.tool_settings);
    s.brush_presets_changed();
    if s.tools.remembered_preset_entry() != previous_entry {
        s.tools.brush_changed();
    }
    Ok(json!({ "name": name, "group": group, "toolSettings": tool_settings }))
}

/// Mark a preset as the one the current brush was picked from. The tip grids' click copies only
/// the tip fields (the rest of the brush stays), so the engine cannot infer the preset from the
/// brush: the UI names it. Selection is by identity, so look-alike duplicates stay distinct.
fn presets_set_current(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.setCurrent";
    let i = addressed(s, p, "name", "occurrence", cmd)?;
    // The click's `tools.setBrush` refuses a tip that can't be loaded, so the current preset stays then too. Only the
    // tip counts: the preset's dual tip and texture are not copied.
    let mut tip = BrushSettings { tip: s.tools.presets[i].brush.tip.clone(), ..Default::default() };
    s.load_brush_tips(&mut tip).map_err(|e| bad(cmd, e))?;
    let name = s.tools.presets[i].name.clone();
    s.tools.current_preset = Some(name.clone());
    s.tools.current_preset_occurrence = occurrence_param(p, "occurrence", cmd)?;
    s.tools.pending_preset_entry = None;
    s.tools.brush_changed();
    Ok(json!({ "name": name }))
}

fn brush_source_area(d: &DocState) -> Rect {
    d.doc.selection.as_ref().map_or_else(|| d.doc.bounds(), |sel| sel.content_bounds().intersect(&d.doc.bounds()))
}

fn has_selection_and_pixels(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document")?;
    if crate::pattern_cmds::layer_mask_targeted(s) {
        return Err("a layer mask is the target".into());
    }
    // The area the command reads (selection, else canvas) is limited, not just the painted
    // extent, like Photoshop (#14275).
    let area = brush_source_area(d);
    if area.width().max(area.height()) > MAX_DEFINED_TIP {
        return Err(format!("the area is larger than {MAX_DEFINED_TIP} px"));
    }
    Ok(())
}

mod native_gradient_projection;

/// Where Define Brush Preset reads the tip from (#18233): the merged colour image, one colour channel of it, or a
/// grey plane (an alpha or spot channel, or the Quick Mask).
enum TipSource<'a> {
    Composite,
    /// The first targeted colour channel in panel order, of an RGB document.
    Color(usize),
    Plane(&'a photocraft_doc::AlphaChannel),
}

fn tip_source(d: &crate::DocState) -> TipSource<'_> {
    use crate::channel_cmds::ChannelTarget;
    // An active Quick Mask is the source whichever channel the panel still targets.
    if let Some(quick_mask) = d.doc.quick_mask.as_ref() {
        return TipSource::Plane(quick_mask);
    }
    match d.channel_view.target {
        ChannelTarget::Alpha(i) => d.doc.channels.get(i).map_or(TipSource::Composite, TipSource::Plane),
        ChannelTarget::Composite => TipSource::Composite,
        ChannelTarget::Color(_) if d.doc.mode == photocraft_color::ColorMode::Rgb => d
            .channel_view
            .color_selection(crate::channel_cmds::color_count(&d.doc))
            .and_then(|c| c.indices().next())
            .map_or(TipSource::Composite, TipSource::Color),
        _ => TipSource::Composite,
    }
}

/// The empty sampled area error shared by Define Brush Preset and its script command.
pub const EMPTY_BRUSH_AREA: &str = "Could not complete the command because the selected area is empty.";

/// Whether Define Brush Preset would find any paint in the visible composite and selection.
pub fn brush_source_is_empty(s: &Session) -> Result<bool> {
    has_selection_and_pixels(s).map_err(EngineError::Other)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let area = brush_source_area(d);
    if area.is_empty() {
        return Ok(true);
    }
    brush_source_len(d, area, false, 0)?;
    let mut has_paint = false;
    read_brush_densities(
        s,
        area,
        None,
        false,
        |_, density| {
            if sampled_paint(density) {
                has_paint = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
        |doc, area, sink| photocraft_compose::try_render_bands(doc, area, 64, sink),
    )?;
    Ok(!has_paint)
}

enum BrushSampleStop {
    Done,
    Error(EngineError),
}

type BrushBandResult = std::result::Result<(), BrushSampleStop>;
type BrushRenderResult = std::result::Result<(), RenderBandsError<BrushSampleStop>>;

fn prepare_native_gray(s: &Session) -> Result<Option<native_gradient_projection::Prepared>> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if !matches!(tip_source(d), TipSource::Composite) {
        return Ok(None);
    }
    let doc = &d.doc;
    let area = doc.selection.as_ref().map_or_else(|| doc.bounds(), |sel| sel.content_bounds().intersect(&doc.bounds()));
    let remaining = crate::allocation::MAX_DENSE_BYTES.saturating_sub(brush_capture_working_bytes(doc, area, true));
    let remaining = usize::try_from(remaining).map_err(|_| crate::allocation::error("defining a brush from the selection", "working budget overflowed"))?;
    native_gradient_projection::prepare(s, remaining)
}

fn render_brush_bands(
    native: Option<&native_gradient_projection::Prepared>,
    doc: &Document,
    area: Rect,
    sink: &mut dyn FnMut(Buffer) -> BrushBandResult,
) -> BrushRenderResult {
    if let Some(prepared) = native {
        let styles = prepared.styles();
        photocraft_compose::gray_bands::render_with_styles(doc, area, 0, &prepared.transform, &styles, sink).map_err(|e| match e {
            photocraft_compose::gray_bands::Error::Allocation(e) => RenderBandsError::Allocation(e),
            photocraft_compose::gray_bands::Error::Sink(e) => RenderBandsError::Sink(e),
            photocraft_compose::gray_bands::Error::Source(e) => RenderBandsError::Sink(BrushSampleStop::Error(bad("brush.defineFromSelection", e))),
        })
    } else {
        photocraft_compose::try_render_bands(doc, area, 0, sink)
    }
}

fn define_from_selection(s: &mut Session, p: &Value) -> Result<Value> {
    let native = prepare_native_gray(s)?;
    let native_gray = native.is_some();
    let preparation_bytes = native.as_ref().map_or(0, |prepared| prepared.preparation_bytes as u64);
    define_from_selection_with_renderer_budget(s, p, native_gray, preparation_bytes, |doc, area, sink| render_brush_bands(native.as_ref(), doc, area, sink))
}

fn brush_capture_working_bytes(doc: &photocraft_doc::Document, area: Rect, native_gray: bool) -> u64 {
    let len = u64::from(area.width()).saturating_mul(u64::from(area.height()));
    let mask_bytes = doc.selection.as_ref().map_or(0, |sel| (sel.channels() as u64).saturating_mul(4));
    let band_rows = area.height().min(photocraft_compose::band_rows_for(area.width(), 0) as u32);
    let band_pixel_bytes = if native_gray {
        let rgba = std::mem::size_of::<[f32; 4]>() as u64;
        let cmyka = std::mem::size_of::<[f32; 5]>() as u64;
        let coverage = std::mem::size_of::<f32>() as u64;
        let tile = photocraft_compose::RENDER_TILE as u32;
        // The tile backdrop stays live while native samples and their projected RGBA are read.
        // A tiled band also retains the separate output that receives the finished tiles.
        let separate_band = if area.width() > tile || band_rows > tile { rgba } else { 0 };
        2 * rgba + cmyka + coverage + separate_band
    } else {
        16
    };
    let band_bytes = u64::from(area.width()).saturating_mul(u64::from(band_rows)).saturating_mul(band_pixel_bytes);
    len.saturating_mul(4u64.saturating_add(mask_bytes)).saturating_add(band_bytes)
}

/// Reads the trimmed tip Define Brush Preset would store.
pub fn sample_selection_brush(s: &Session) -> Result<BrushSettings> {
    has_selection_and_pixels(s).map_err(|msg| bad("brush.defineFromSelection", msg))?;
    let native = prepare_native_gray(s)?;
    let native_gray = native.is_some();
    let preparation_bytes = native.as_ref().map_or(0, |prepared| prepared.preparation_bytes as u64);
    sample_selection_brush_with_renderer(s, native_gray, preparation_bytes, |doc, area, sink| render_brush_bands(native.as_ref(), doc, area, sink))
        .map(|(brush, _, _)| brush)
}

#[cfg(test)]
fn define_from_selection_with_renderer(
    s: &mut Session,
    p: &Value,
    render: impl FnOnce(&Document, Rect, &mut dyn FnMut(Buffer) -> BrushBandResult) -> BrushRenderResult,
) -> Result<Value> {
    let native_gray = s.active().is_some_and(|d| matches!(tip_source(d), TipSource::Composite) && photocraft_compose::gray_bands::supports(&d.doc));
    define_from_selection_with_renderer_budget(s, p, native_gray, 0, render)
}

fn define_from_selection_with_renderer_budget(
    s: &mut Session,
    p: &Value,
    native_gray: bool,
    preparation_bytes: u64,
    render: impl FnOnce(&Document, Rect, &mut dyn FnMut(Buffer) -> BrushBandResult) -> BrushRenderResult,
) -> Result<Value> {
    let name = name_param(p, "brush.defineFromSelection")?.trim().to_string();
    let (mut brush, tw, th) = sample_selection_brush_with_renderer(s, native_gray, preparation_bytes, render)?;
    brush.tip_name = Some(name.clone());
    // Defining a tip adds a preset, even when its name already exists.
    s.tools.pending_preset_entry = None;
    s.tools.current_preset_occurrence = s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(&name)).count();
    let preset = BrushPreset {
        name: name.clone(),
        brush,
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: PresetCaptures { tool_settings: false, ..Default::default() },
    };
    // The new tip becomes the current brush, but the options bar keeps its Mode, Opacity, Flow, pressure
    // toggles and Smoothing, and any locked section, as picking the preset later does (#23118).
    let current = preset.picked_over(&s.tools.brush);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
    s.brush_presets_changed();
    *s.tools.brush = current;
    s.tools.current_preset = Some(name.clone());
    s.tools.brush_changed();
    Ok(json!({ "name": name, "width": tw, "height": th }))
}

/// The tip sampled from the selection. `native_gray`: `render` gives native CMYK/Lab samples as
/// numeric grey; only pixels whose channels differ (colours Mode > Grayscale leaves unconverted,
/// as a frame's stroke) still take the working-grey conversion.
fn sample_selection_brush_with_renderer(
    s: &Session,
    native_gray: bool,
    preparation_bytes: u64,
    render: impl FnOnce(&Document, Rect, &mut dyn FnMut(Buffer) -> BrushBandResult) -> BrushRenderResult,
) -> Result<(BrushSettings, u32, u32)> {
    let cmd = "brush.defineFromSelection";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let area = brush_source_area(d);
    if area.is_empty() {
        return Err(bad(cmd, "the selection is empty"));
    }
    let len = brush_source_len(d, area, native_gray, preparation_bytes)?;
    let mut v = crate::allocation::filled(len, 0.0, "defining a brush from the selection")?;
    // A selection mask, when present, is a second buffer of the same size; it must fail gracefully too
    // (review of #5469), so read it through the fallible allocator.
    let selection = d.doc.selection.as_ref().map(|mask| crate::allocation::read_region(mask, area, "defining a brush from the selection")).transpose()?;
    read_brush_densities(
        s,
        area,
        selection.as_deref(),
        native_gray,
        |i, density| {
            v[i] = density;
            ControlFlow::Continue(())
        },
        render,
    )?;
    let (mut brush, tw, th) = sampled_brush(cmd, &v, area.width() as usize, area.height() as usize).map_err(|error| match error {
        EngineError::BadParams { ref msg, .. } if msg == "the pixels contain no paint (all white or transparent)" => {
            EngineError::Other(EMPTY_BRUSH_AREA.into())
        }
        other => other,
    })?;
    // Defined tips start at 10%; image imports retain the shared helper's 25%.
    brush.spacing = 0.10;
    Ok((brush, tw, th))
}

fn brush_source_len(d: &DocState, area: Rect, native_gray: bool, preparation_bytes: u64) -> Result<usize> {
    // The sampled tip is one f32 buffer over the source area; a large area must fail
    // gracefully instead of aborting the process on allocation, so reserve it fallibly. The
    // multiply is checked too: on a 32-bit target (wasm32) it can overflow where the rest of
    // this command is already fallible.
    let len = (area.width() as usize)
        .checked_mul(area.height() as usize)
        .ok_or_else(|| crate::allocation::error("defining a brush from the selection", "requested size overflowed"))?;
    // Sparse canvases can span huge areas. Density and selection remain live while the
    // compositor holds one band, not a full-canvas RGBA plane; account for that actual
    // maximum band and a channel plane before allocating any sampling buffers.
    let plane_bytes = match tip_source(d) {
        TipSource::Plane(ch) => (ch.surface.channels() as u64).saturating_mul(4),
        _ => 0,
    };
    let dense_bytes =
        brush_capture_working_bytes(&d.doc, area, native_gray).saturating_add((len as u64).saturating_mul(plane_bytes)).saturating_add(preparation_bytes);
    if dense_bytes > crate::allocation::MAX_DENSE_BYTES {
        return Err(EngineError::Other(format!(
            "defining a brush from the selection would need {} MB of working memory for a {} x {} px area (limit {} MB); the document was not changed",
            dense_bytes >> 20,
            area.width(),
            area.height(),
            crate::allocation::MAX_DENSE_BYTES >> 20
        )));
    }
    Ok(len)
}

/// The selection coverage of one source row: `(samples, stride)`, from the dense copy or the one-row buffer.
fn selected_row<'a>(
    mask_row: &'a mut Option<(&Surface, Vec<f32>)>,
    dense_selection: Option<&'a [f32]>,
    stride: usize,
    area: Rect,
    y: i32,
) -> Option<(&'a [f32], usize)> {
    if let Some((mask, coverage)) = mask_row {
        mask.sample_row_strided(y, area.x0, 1, 0, coverage);
        Some((coverage.as_slice(), 1))
    } else {
        let start = (y - area.y0) as usize * area.width() as usize;
        dense_selection.map(|samples| (&samples[start * stride..], stride))
    }
}

/// Read the nonzero selected densities, stopping when the visitor has enough.
/// The probe has no dense selection copy, so it reads one mask row at a time.
fn read_brush_densities(
    s: &Session,
    area: Rect,
    dense_selection: Option<&[f32]>,
    native_gray: bool,
    mut visit: impl FnMut(usize, f32) -> ControlFlow<()>,
    render: impl FnOnce(&Document, Rect, &mut dyn FnMut(Buffer) -> BrushBandResult) -> BrushRenderResult,
) -> Result<()> {
    use crate::color_cmds::ColorExt;
    use photocraft_color::ColorMode;

    let cmd = "brush.defineFromSelection";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let w = area.width() as usize;
    let mask = d.doc.selection.as_ref();
    let mut mask_row = match (mask, dense_selection) {
        (Some(mask), None) => Some((mask, crate::allocation::filled(w, 0.0, "defining a brush from the selection")?)),
        _ => None,
    };
    let stride = mask.map_or(1, Surface::channels);
    let source_tip = tip_source(d);
    let plane = match source_tip {
        // A tile that cannot be read back from the scratch disk is not a lack of memory: say what failed.
        TipSource::Plane(ch) => match ch.surface.try_read_region(area) {
            Ok(read) => Some((read, ch.surface.channels())),
            Err(photocraft_raster::AllocationError::ScratchRead(why)) => {
                return Err(EngineError::Other(format!(
                    "the channel's pixels could not be read back from the scratch disk ({why}); the brush preset was not changed"
                )));
            }
            Err(error) => return Err(error.into()),
        },
        _ => None,
    };
    // A spot channel or ink stores ink (#28466): its value is the density, where any other plane stores the grey it
    // shows and its darkness is the density.
    let ink_plane = matches!(source_tip, TipSource::Plane(ch) if ch.spot.is_some());
    let color_channel = match source_tip {
        TipSource::Color(k) => Some(k),
        _ => None,
    };
    let make_gray = || {
        // The compositor keeps RGB document encoding; other document models produce
        // the existing RGB numeric view (including the document-profile CMYK conversion).
        let source = if d.doc.mode == ColorMode::Rgb {
            s.color().document_profile(&d.doc)
        } else {
            crate::color_cmds::working_profile(photocraft_color::ColorMode::Rgb)
        };
        // RGB captures use Image > Mode > Grayscale's working space and conversion settings.
        // Other colour models still arrive in the compositor's existing RGB view.
        let (destination, intent, bpc) = if d.doc.mode == ColorMode::Rgb {
            (s.color().working(ColorMode::Grayscale), s.color().settings.intent(), s.color().settings.bpc)
        } else {
            (std::sync::Arc::new(craft_cms::Builtin::SGray.profile().clone()), craft_cms::Intent::RelativeColorimetric, true)
        };
        let options = craft_cms::TransformOptions { intent, bpc, ..Default::default() };
        craft_cms::cached(&source, &destination, options).map_err(|e| bad(cmd, format!("cannot convert brush source to gray: {e}")))
    };
    let gray_document = d.doc.mode == ColorMode::Grayscale;
    let mut gray = if matches!(source_tip, TipSource::Composite) && !native_gray && !gray_document { Some(make_gray()?) } else { None };
    let mut converted = [0.0f32; 16];
    // Keep the allocation boundary fallible before entering compositor-owned scratch storage.
    crate::allocation::checkpoint("defining a brush from the selection")?;
    let rendered = if let Some((grey, gc)) = &plane {
        // The channel as greyscale, dark = density; the image content is ignored.
        (|| -> std::result::Result<(), BrushSampleStop> {
            for row in 0..area.height() as usize {
                let y = area.y0 + row as i32;
                let selected_row = selected_row(&mut mask_row, dense_selection, stride, area, y);
                for x in 0..w {
                    let i = row * w + x;
                    let selected = selected_row.map_or(1.0, |(samples, stride)| samples[x * stride]);
                    // Known-zero contributions leave the freshly zeroed density alone.
                    if selected == 0.0 {
                        continue;
                    }
                    // A non-finite sample would otherwise become an artificial hole in the tip.
                    if !grey[i * gc].is_finite() {
                        return Err(BrushSampleStop::Error(bad(cmd, "brush source contains a non-finite channel value")));
                    }
                    let density = if ink_plane { grey[i * gc] } else { 1.0 - grey[i * gc] };
                    if visit(i, (density * selected).clamp(0.0, 1.0)).is_break() {
                        return Err(BrushSampleStop::Done);
                    }
                }
            }
            Ok(())
        })()
        .map_err(photocraft_compose::RenderBandsError::Sink)
    } else {
        render(&d.doc, area, &mut |band| {
            for (row, pixels) in band.px.chunks_exact(w).enumerate() {
                let y = band.rect.y0 + row as i32;
                let start = (y - area.y0) as usize * w;
                let selected_row = selected_row(&mut mask_row, dense_selection, stride, area, y);
                for (x, c) in pixels.iter().enumerate() {
                    let selected = selected_row.map_or(1.0, |(samples, stride)| samples[x * stride]);
                    if selected == 0.0 || c[3] == 0.0 {
                        continue;
                    }
                    // A sampled profile curve can clamp infinity to a finite endpoint;
                    // reject contributing invalid source values before the CMS can hide them.
                    if c.iter().any(|channel| !channel.is_finite()) {
                        return Err(BrushSampleStop::Error(bad(cmd, "brush source contains a non-finite colour channel")));
                    }
                    let density = if let Some(k) = color_channel {
                        // One colour channel shown as greyscale: no working-grey conversion.
                        let value = c[k] * c[3] + (1.0 - c[3]);
                        ((1.0 - value) * selected).clamp(0.0, 1.0)
                    } else {
                        // Composite over white before the nonlinear gray conversion. The
                        // selection scales the resulting density once; alpha is already in it.
                        let over_white = [c[0], c[1], c[2]].map(|channel| channel * c[3] + (1.0 - c[3]));
                        // Native CMYK/Lab was converted before blending. Ordinary Gray pixels are
                        // numeric too, but unconverted RGB metadata (such as a coloured artboard,
                        // foreign solid, or frame stroke) can still contribute chromatic pixels.
                        let numeric_gray = (native_gray || gray_document) && c[0] == c[1] && c[1] == c[2];
                        let value = if numeric_gray {
                            over_white[0]
                        } else {
                            let transform = match &gray {
                                Some(transform) => transform,
                                None => gray.insert(make_gray().map_err(BrushSampleStop::Error)?),
                            };
                            transform
                                .eval(&over_white, &mut converted)
                                .map_err(|e| BrushSampleStop::Error(bad(cmd, format!("cannot convert brush source to gray: {e}"))))?;
                            converted[0]
                        };
                        if !value.is_finite() {
                            return Err(BrushSampleStop::Error(bad(cmd, "brush source converted to a non-finite gray value")));
                        }
                        ((1.0 - value) * selected).clamp(0.0, 1.0)
                    };
                    if visit(start + x, density).is_break() {
                        return Err(BrushSampleStop::Done);
                    }
                }
            }
            Ok(())
        })
    };
    match rendered {
        Ok(()) | Err(RenderBandsError::Sink(BrushSampleStop::Done)) => Ok(()),
        Err(RenderBandsError::Sink(BrushSampleStop::Error(error))) => Err(error),
        Err(RenderBandsError::Allocation(error)) => Err(crate::allocation::error("defining a brush from the selection", &error.to_string())),
    }
}

pub(crate) fn set_brush(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "tools.setBrush";
    let mut b = (*s.tools.brush).clone();
    let mut picked = None;
    let mut picked_color = None;
    let mut picked_pattern = None;
    let mut picked_eraser_mode = None;
    // Which of the presets sharing `preset`'s name: 0 the first (#25070, the picker's Escape puts back the one it had).
    let occurrence = occurrence_param(p, "presetOccurrence", cmd)?;
    if let Some(name) = p.get("preset").and_then(Value::as_str) {
        let preset = s
            .tools
            .presets
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(name))
            .nth(occurrence)
            .ok_or_else(|| bad(cmd, format!("no brush preset named `{name}`")))?;
        b = preset.picked_over(&s.tools.brush);
        picked_color = preset.captures.color.then_some(preset.brush.color);
        picked_pattern = preset.captures.pattern.clone();
        // An update can take the tool settings out of a preset that has a mode.
        picked_eraser_mode = preset.captures.eraser_mode.filter(|_| preset.captures.tool_settings);
        picked = Some(name.to_string());
    }
    let reset = flag(p, "reset", false);
    let allow_zero_opacity = flag(p, "allowZeroOpacity", false);
    // Only a call that brings an opacity (its own, or a picked preset's) is floored: a stored 0 %
    // from the HUD drag survives an unrelated edit such as a size or Flow change (#17618).
    let brings_opacity = p.get("preset").is_some() || p.get("opacity").is_some() || p.get("brush").and_then(|i| i.get("opacity")).is_some();
    if reset {
        b = BrushSettings::default();
    }
    let mut patch = p.clone();
    if let Some(o) = patch.as_object_mut() {
        for k in ["preset", "presetOccurrence", "reset", "coalesce", "allowZeroOpacity"] {
            o.remove(k);
        }
        if let Some(inner) = o.remove("brush") {
            let tmp = merge_brush(&b, &inner, cmd)?;
            // Before the second merge: a non-finite value would serialise as `null` there and be
            // reported as a type error instead of naming the value (#977).
            validate_brush(&tmp, cmd)?;
            b = tmp;
        }
    }
    b = merge_brush(&b, &patch, cmd)?;
    validate_brush(&b, cmd)?;
    // The painting tools' Opacity takes 1-100 %, as in Photoshop: a 0 % brush paints nothing (#11812).
    // The on-canvas HUD opacity drag is allowed to reach 0 % (#17618).
    if brings_opacity && !allow_zero_opacity {
        b.opacity = b.opacity.max(0.01);
    }
    // The Mixer Brush's Load and Flow take 1-100 % too (#11951): a call that brings either keeps at least 1 %, and a
    // value stored before stays as it was until a call sets it.
    let brings_mixer = |k: &str| {
        p.get("preset").is_some()
            || p.get("mixer").and_then(|m| m.get(k)).is_some()
            || p.get("brush").and_then(|i| i.get("mixer")).and_then(|m| m.get(k)).is_some()
    };
    if brings_mixer("load") {
        b.mixer.load = b.mixer.load.max(MIN_MIXER_FRACTION);
    }
    if brings_mixer("flow") {
        b.mixer.flow = b.mixer.flow.max(MIN_MIXER_FRACTION);
    }
    // Loading a stored tip can fail. Finish preparing the brush before changing its identity or
    // foreground colour, so a failed pick leaves the entire current brush state intact.
    s.load_brush_tips(&mut b).map_err(|e| bad(cmd, e))?;
    // The picked preset stays "the current brush" across later edits, so `brush.presets.update`
    // knows what to overwrite. Only once the brush is accepted: a failed call leaves no state
    // behind (a `reset` wins over a `preset`, as it replaces the whole brush).
    if reset {
        s.tools.current_preset = None;
        s.tools.pending_preset_entry = None;
    } else if let Some(name) = picked {
        s.tools.current_preset = Some(name);
        s.tools.current_preset_occurrence = occurrence;
        s.tools.pending_preset_entry = None;
        // A preset saved with Include Color brings its colour as the foreground (Photoshop).
        if let Some(c) = picked_color {
            s.tools.foreground = c;
        }
        // A pick without a pattern, or with one the library no longer has, leaves the pending one alone: a script
        // picks several presets before the shell takes it, and the last one with a usable pattern wins, as separate
        // commands would.
        if let Some(pattern) = picked_pattern.filter(|id| s.patterns.items.iter().any(|p| &p.id == id)) {
            s.tools.picked_pattern = Some(pattern);
        }
        if let Some(mode) = picked_eraser_mode {
            s.tools.picked_eraser_mode_switched |= s.tools.picked_eraser_mode.is_some_and(|pending| pending != mode);
            s.tools.picked_eraser_mode = Some(mode);
        }
    }
    let mut before = std::mem::replace(&mut *s.tools.brush, b);
    // A brush the call built anew holds a new tip source: when the tip is the one it had, it keeps its revision, so the
    // views that show the tip replay. A stored tip's equality ignores whether its full bitmap is loaded, so a tip that
    // loaded only now keeps the new value: swapping the old one back would drop the bitmap (#16252).
    if s.tools.brush.tip == before.tip && s.tools.brush.tip.is_loaded() == before.tip.is_loaded() {
        std::mem::swap(&mut s.tools.brush.tip, &mut before.tip);
    }
    // A coalesced gesture (one slider drag) journals as one call: remember the brush it started from.
    let key = p.get("coalesce").and_then(Value::as_str).filter(|_| p.get("preset").is_none() && p.get("reset").is_none());
    let continuing = |s: &Session, k: &str| {
        s.tools.brush_gesture.as_ref().is_some_and(|(g, _)| g == k)
            && s.journal.last().is_some_and(|(id, lp)| id == cmd && lp.get("coalesce").and_then(Value::as_str) == Some(k))
    };
    match key {
        Some(k) if continuing(s, k) => {}
        Some(k) => s.tools.brush_gesture = Some((k.to_string(), before)),
        None => s.tools.brush_gesture = None,
    }
    // The one accepted brush change everyone (UI sliders, control channel, presets) lands here.
    s.tools.brush_changed();
    Ok(brush_json(&s.tools.brush))
}

/// Remember the current brush in `Preferences::last_brush` (see [`remembered_brush`]). Called
/// every frame while the pointer is up, so it is change-driven: `ToolState::brush_rev` is compared
/// with the revision already saved and an unchanged brush clones and serialises nothing.
pub fn remember_brush(s: &mut Session) {
    if s.tools.brush_rev == s.tools.brush_saved_rev {
        return;
    }
    let Some(now) = remembered_brush(s) else { return };
    if s.prefs().last_brush != now {
        s.prefs.edit(|p| p.last_brush = now);
    }
    s.tools.brush_saved_rev = s.tools.brush_rev;
}

/// The current brush as JSON for `Preferences::last_brush`: settings plus tip references, no full
/// bitmap. `None` while a sampled bitmap too big to embed is current (only before the store
/// externalizes it; see [`ref_tip`]), so the previous remembered brush stands.
fn remembered_brush(s: &Session) -> Option<Value> {
    let mut value = json!({ "preset": s.tools.current_preset.clone(), "brush": remembered_settings(&s.tools.brush)? });
    if (s.tools.pending_preset_entry.is_some()
        || s.tools.current_preset.as_ref().is_some_and(|name| s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).nth(1).is_some()))
        && let Some(entry) = s.tools.remembered_preset_entry()
    {
        value["presetEntry"] = json!(entry);
    }
    if s.tools.current_preset.is_some() && s.tools.current_preset_occurrence != 0 {
        value["presetOccurrence"] = json!(s.tools.current_preset_occurrence);
    }
    Some(value)
}

/// A brush as JSON for the preferences (the last brush, each painting tool's own brush): its
/// settings with stored tips as references, never their full bitmaps. `None` while a sampled
/// bitmap too big to embed is in it (only before the preset store externalizes it). A texture made
/// from a library pattern (`pattern_id`) too big to embed is remembered by that id alone: the
/// tile is made again from the library when the brush is read back ([`restored_settings`]). The
/// too big pattern of a texture that is off and names no library pattern is left out instead.
pub fn remembered_settings(b: &BrushSettings) -> Option<Value> {
    let (tip, dual) = (ref_tip(&b.tip)?, ref_tip(&b.dual_brush.tip)?);
    let mut c = b.clone();
    (c.tip, c.dual_brush.tip) = (tip.into(), dual);
    match ref_pattern(&b.texture.pattern) {
        Some(pattern) => c.texture.pattern = pattern,
        // The library pattern comes back by its id, with the texture on or off (#27447).
        None if b.texture.pattern_id.is_some() => c.texture.pattern = Pattern::placeholder(),
        // A texture that is off paints nothing, so its pattern does not keep the brush from being remembered (#27447).
        None if !b.texture.enabled => (c.texture.pattern, c.texture.pattern_id) = (Pattern::default(), None),
        None => return None,
    }
    serde_json::to_value(&c).ok()
}

/// The brush of a recorded stroke as JSON: as [`remembered_settings`], or in full with a bitmap too big for that. A library
/// pattern does not go by its id here: the stroke must not depend on what the library holds when it is painted. Neither does
/// the generated pattern that stands in for one the library could not give.
pub fn recorded_settings(b: &BrushSettings) -> Value {
    if b.texture.pattern_id.is_some() && matches!(b.texture.pattern, Pattern::Procedural { .. }) {
        let mut painted = b.clone();
        painted.texture.pattern_id = None;
        return recorded_settings(&painted);
    }
    let references = ref_pattern(&b.texture.pattern).and_then(|_| remembered_settings(b));
    references.unwrap_or_else(|| brush_json(b))
}

/// A brush remembered by [`remembered_settings`], read back at launch: `None` when the value is
/// not a brush or fails the checks `tools.setBrush` makes (a size or scatter out of range). The
/// options-bar values are clamped to the ranges their controls allow (size 1..max px; opacity
/// 1..100 %; hardness, flow and smoothing 0..100 %), and stored tips load when the store is attached (else
/// they paint with their previews until `PresetStoreExt::attach_preset_store`). A texture
/// remembered by the id of a library pattern gets its tile from the library (a saved pattern's
/// again when the store is attached).
pub fn restored_settings(s: &Session, v: &Value) -> Option<BrushSettings> {
    if !v.is_object() {
        return None;
    }
    let mut b = merge_brush(&BrushSettings::default(), v, "brush.restore").ok()?;
    // A size or spacing (main or dual tip) remembered below its range reads back at its minimum; one above it, or not a number, does not read back.
    if b.size < 1.0 {
        b.size = 1.0;
    }
    if b.spacing < crate::brush_defs::MIN_SPACING {
        b.spacing = crate::brush_defs::MIN_SPACING;
    }
    if b.dual_brush.spacing < crate::brush_defs::MIN_SPACING {
        b.dual_brush.spacing = crate::brush_defs::MIN_SPACING;
    }
    if b.dual_brush.size <= 0.0 {
        b.dual_brush.size = crate::brush_defs::MIN_BRUSH_SIZE;
    }
    validate_brush(&b, "brush.restore").ok()?;
    for f in [&mut b.hardness, &mut b.opacity, &mut b.flow, &mut b.smoothing.amount] {
        *f = if f.is_nan() { 1.0 } else { f.clamp(0.0, 1.0) };
    }
    // Opacity takes 1-100 %, as `tools.setBrush` floors it: a brush remembered at 0 % (saved
    // before that floor) would show 1 % but paint nothing (#11812).
    b.opacity = b.opacity.max(0.01);
    let _ = s.load_brush_tips(&mut b);
    Some(b)
}

/// Restore `Preferences::last_brush` into the session at launch (a missing or malformed value
/// keeps the default brush). Stored tips load when the preset store attaches.
pub fn restore_brush(s: &mut Session) {
    let v = s.prefs().last_brush.clone();
    let Some(b) = v.get("brush").and_then(|b| restored_settings(s, b)) else { return };
    *s.tools.brush = b;
    s.tools.current_preset = v.get("preset").and_then(Value::as_str).map(str::to_string);
    s.tools.current_preset_occurrence = v.get("presetOccurrence").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or_default();
    s.tools.pending_preset_entry = v.get("presetEntry").and_then(|entry| serde_json::from_value(entry.clone()).ok());
    if s.preset_store().is_some() || s.tools.pending_preset_entry.as_ref().is_some_and(|(group, _)| group.is_none()) {
        s.tools.resolve_pending_preset();
    }
    // What was just restored is exactly what the preferences hold: nothing new to write.
    s.tools.brush_saved_rev = s.tools.brush_rev;
}

/// A tip for remembering: a loaded stored tip drops its full bitmap (it serialises as a reference
/// then); a sampled bitmap bigger than a preview would enter the prefs document whole.
fn ref_tip(t: &TipShape) -> Option<TipShape> {
    match t {
        TipShape::Stored(r) if r.full.is_some() => Some(TipShape::Stored(StoredTile { full: None, ..r.clone() })),
        TipShape::Sampled(g) if g.width > PREVIEW_SIDE || g.height > PREVIEW_SIDE => None,
        t => Some(t.clone()),
    }
}

fn ref_pattern(p: &Pattern) -> Option<Pattern> {
    match p {
        Pattern::Stored(r) if r.full.is_some() => Some(Pattern::Stored(StoredTile { full: None, ..r.clone() })),
        Pattern::Tile(g) if g.width > PREVIEW_SIDE || g.height > PREVIEW_SIDE => None,
        p => Some(p.clone()),
    }
}

/// The brush as JSON with the bitmaps (sampled tips, pattern tiles) that `skip` names replaced by
/// placeholders: they can be megabytes of base64, and skipped ones are equal on both sides.
fn light_json(b: &BrushSettings, skip: (bool, bool, bool)) -> Value {
    let mut c = b.clone();
    if skip.0 {
        c.tip = TipShape::Round.into();
    }
    if skip.1 {
        c.dual_brush.tip = TipShape::Round;
    }
    if skip.2 {
        c.texture.pattern = photocraft_paint::Pattern::default();
    }
    serde_json::to_value(&c).unwrap_or(Value::Null)
}

/// Fields of `new` that differ from `old`, nested objects diffed key by key: the minimal
/// `tools.setBrush` `brush` patch that turns `old` into `new` (`{}` when nothing changed).
pub fn brush_patch(old: &BrushSettings, new: &BrushSettings) -> Value {
    let skip = (old.tip == new.tip, old.dual_brush.tip == new.dual_brush.tip, old.texture.pattern == new.texture.pattern);
    fn diff(a: &Value, b: &Value) -> Option<Value> {
        match (a, b) {
            (Value::Object(ao), Value::Object(bo)) => {
                let mut out = serde_json::Map::new();
                for (k, bv) in bo {
                    match ao.get(k) {
                        Some(av) => {
                            if let Some(d) = diff(av, bv) {
                                out.insert(k.clone(), d);
                            }
                        }
                        None => {
                            out.insert(k.clone(), bv.clone());
                        }
                    }
                }
                (!out.is_empty()).then_some(Value::Object(out))
            }
            // Enums with payloads (tips, patterns) are replaced whole.
            _ => (a != b).then(|| b.clone()),
        }
    }
    let mut patch = diff(&light_json(old, skip), &light_json(new, skip)).unwrap_or_else(|| json!({}));
    // This readback is derived from the axis flags. Sending it alongside a
    // one-axis delta would also overwrite the other axis through the legacy alias.
    if let Some(pose) = patch.get_mut("pose").and_then(Value::as_object_mut) {
        pose.remove("overrideTilt");
    }
    // Replacing the tip without naming `tipName` clears it in `merge_brush`, so keep an
    // unchanged sampled tip name when switching between two tips that share one.
    if !skip.0
        && let Some(obj) = patch.as_object_mut()
        && !obj.contains_key("tipName")
        && let Some(name) = &new.tip_name
    {
        obj.insert("tipName".into(), json!(name));
    }
    // A brush without a tip name has no `tipName` key to diff, so name the clearing of one.
    if old.tip_name.is_some()
        && new.tip_name.is_none()
        && let Some(obj) = patch.as_object_mut()
    {
        obj.insert("tipName".into(), Value::Null);
    }
    // The same for the texture's library pattern: a new pattern clears its id in `merge_brush`, and an id that is
    // gone has no key to diff.
    if old.texture.pattern_id.is_some() && (!skip.2 || new.texture.pattern_id.is_none()) {
        patch["texture"]["patternId"] = json!(new.texture.pattern_id);
    }
    patch
}

/// Journal hook ([`Session::execute`]): consecutive `tools.setBrush` calls with the same
/// `coalesce` key (one drag in the options bar or the Brush Settings panel) are one journal
/// entry, the patch from the brush before the gesture to the brush now. Returns true when the
/// call was folded into the previous entry.
pub fn coalesce_journal(s: &mut Session, id: &str, params: &Value) -> bool {
    if id != "tools.setBrush" {
        return false;
    }
    let Some(key) = params.get("coalesce").and_then(Value::as_str) else { return false };
    let Some((gk, start)) = s.tools.brush_gesture.as_ref() else { return false };
    if gk != key {
        return false;
    }
    let patch = brush_patch(start, &s.tools.brush);
    match s.journal.last_mut() {
        Some((last, lp)) if last == id && lp.get("coalesce").and_then(Value::as_str) == Some(key) => {
            let mut folded = json!({ "brush": patch, "coalesce": key });
            // A drag that ended at 0 % opacity (#17618) must replay to 0 %, not to the 1 % floor.
            if folded["brush"].get("opacity").is_some() && s.tools.brush.opacity < 0.01 {
                folded["allowZeroOpacity"] = json!(true);
            }
            *lp = folded;
            true
        }
        _ => false,
    }
}

macro_rules! spec {
    ($id:literal, $label:literal, $params:literal, $en:expr, $run:expr, $journal:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[], shortcut: None, params: $params, enabled: $en, run: $run, journal: $journal }
    };
}

/// Brush command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "brush.mixer.sample",
            "Sample Mixer Brush",
            r#"{"points":[[x,y,pressure?,tiltX?,tiltY?,rotation?]],"sampleAllLayers":bool=brush setting,"size":px?,"target":"pixels"|"mask"|"quickMask"|{"channel":i}}"#,
            |s| s.active().map(|_| ()).ok_or_else(|| "no document".into()),
            mixer_live::sample,
            true
        ),
        spec!(
            "paint.pencil",
            "Pencil",
            r##"{"points":[[x,y,pressure?,tiltX?,tiltY?,rotation?,timeMs?,wheel?],…],"brush":{…}?,"preset":name?,"size":0.5..5000 px?,"opacity":0..1?,"color":"#rrggbb"?=foreground,"mode":"normal|multiply|screen|…|behind (paints beneath existing pixels)|clear (erases with this brush)"="normal","erase":bool?,"block":bool=false (a hard 16×16 screen-px square, 16/zoom doc px, from 7 screen px before each point to 9 after, each edge rounded; size, opacity, flow, hardness and dynamics ignored: the Eraser's Block mode; 47 px at zoom 1/3 and 23 or 24 px at 2/3),"zoom":view zoom in screen points per px=1,"displayScale":f64=1 (screen pixels per point; with block, the 1/3 and 2/3 sizes apply only at 1),"autoErase":bool=false,"autoEraseBackground":bool? (reuse an Auto Erase choice from an earlier segment),"seed":u64?,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target}"##,
            crate::cmd::has_paintable_or_ink_erase,
            pencil,
            true
        ),
        spec!(
            "paint.mixerBrush",
            "Mixer Brush",
            r##"{"points":[…] (long segments are interpolated),"brush":{…}?,"preset":name?,"size":0.5..5000 px?,"wet":0..100=brush.mixer.wet,"load":0..100=brush.mixer.load,"mix":0..100=brush.mixer.mix,"flow":0..100=brush.mixer.flow,"color":"#rrggbb"?=foreground,"sampleAllLayers":bool=brush.mixer.sampleAllLayers,"cleanAfterStroke":bool=brush.mixer.cleanAfterStroke,"loadAfterStroke":bool=brush.mixer.loadAfterStroke,"seed":u64?,"mixerState":{reservoir,amount,pickup,spatial,color} (optional captured replay state; spatial is null or 4096 RGBA colors)}"##,
            mixer_live::accepts_stroke_context,
            mixer_brush,
            true
        ),
        spec!("brush.mixer.load", "Load Mixer Brush", r##"{"color":"#rrggbb"|[r,g,b,a?] 0..1?=foreground}"##, always, mixer_load, true),
        spec!("brush.mixer.clean", "Clean Mixer Brush", "{}", always, mixer_clean, true),
        spec!(
            "brush.mixer.autoLoad",
            "Mixer Brush Auto-Load",
            r#"{"on":bool? (none: toggle)} → {"on":bool} (the Mixer Brush's Load the brush after each stroke)"#,
            always,
            |s, p| mixer_toggle(s, p, "brush.mixer.autoLoad"),
            true
        ),
        spec!(
            "brush.mixer.autoClean",
            "Mixer Brush Auto-Clean",
            r#"{"on":bool? (none: toggle)} → {"on":bool} (the Mixer Brush's Clean the brush after each stroke)"#,
            always,
            |s, p| mixer_toggle(s, p, "brush.mixer.autoClean"),
            true
        ),
        spec!(
            "brush.mixer.sampleAllLayers",
            "Mixer Brush Sample All Layers",
            r#"{"on":bool? (none: toggle)} → {"on":bool} (the Mixer Brush's Sample All Layers)"#,
            always,
            |s, p| mixer_toggle(s, p, "brush.mixer.sampleAllLayers"),
            true
        ),
        spec!(
            "paint.mixerLoad",
            "Load Mixer Brush",
            r##"{"x":px,"y":px,"size":"point"|1|3|5|11|31|51|101=1,"sampleAllLayers":bool=brush.mixer.sampleAllLayers} → {"loaded":bool,"color"?:[r,g,b,a]} (loads the Mixer Brush reservoir from the canvas colour there, as ⌥-click does; the foreground colour is unchanged; the next strokes keep that load while the foreground stays as it is)"##,
            has_paintable,
            mixer_load_pixel,
            true
        ),
        spec!(
            "paint.colorReplacement",
            "Color Replacement Tool",
            r##"{"points":[…],"brush":{…}?,"size":px?,"mode":"hue|saturation|color|luminosity"="color","sampling":"continuous|once|backgroundSwatch"="continuous","limits":"contiguous|discontiguous|findEdges"="contiguous","tolerance":1..100=30,"toleranceControl":"off|penPressure|stylusWheel"="off" (penPressure: each dab uses tolerance x its pen pressure),"antiAlias":bool=true,"color":"#rrggbb"?=foreground,"target":"pixels"="pixels","seed":u64?}"##,
            crate::cmd::has_paintable,
            color_replacement,
            true
        ),
        spec!(
            "brush.presets.list",
            "List Brush Presets",
            r##"{"full":bool=false} → {presets:[{name,occurrence (which of the presets of that name, 0 the first),group,builtin,size,hardness,tip,pattern (only with Include Pattern: its library id),eraserMode (only when the preset keeps one)}]}"##,
            always,
            presets_list,
            false
        ),
        spec!(
            "brush.presets.save",
            "Save Brush Preset",
            r##"{"name":string,"brush":{…BrushSettings}?=current brush,"captureSize":bool=true (false: picking it keeps the tool's size),"toolSettings":bool=true (false: picking it keeps the tool's mode, opacity, flow and pressure buttons),"color":bool=false (picking it sets the foreground to the current foreground),"pattern":string? (id or name of a library pattern; picking it with the Pattern Stamp makes that the tool's pattern; default: the tool keeps its own),"eraserMode":"brush"|"pencil"? (only with toolSettings; picking it with the Eraser sets that mode; default: the tool keeps its own),"newPreset":bool=false (a name in use: false replaces the first preset of that name, true adds another one)}"##,
            always,
            presets_save,
            true
        ),
        spec!(
            "brush.presets.update",
            "Update Brush Preset",
            r##"{"name":string?=the preset the current brush was picked from,"occurrence":n?=0 (only with `name`: which of the presets of that name, 0 the first),"brush":{…BrushSettings}?=current brush,"toolSettings":bool?=the preset's own (true: picking it restores the mode, opacity, flow and pressure buttons; the result says which applies)}"##,
            always,
            presets_update,
            true
        ),
        spec!(
            "brush.presets.delete",
            "Delete Brush Preset",
            r##"{"name":string,"occurrence":n?=0 (which of the presets named `name`, 0 the first)}"##,
            always,
            presets_delete,
            true
        ),
        spec!(
            "brush.presets.setCurrent",
            "Set Current Brush Preset",
            r##"{"name":string,"occurrence":n?=0 (which of the presets named `name`, 0 the first)}"##,
            always,
            presets_set_current,
            true
        ),
        spec!("brush.defineFromSelection", "Define Brush Preset…", r##"{"name":string}"##, has_selection_and_pixels, define_from_selection, true),
        spec!("brush.get", "Get Brush", "{}", always, |s, _| Ok(brush_json(&s.tools.brush)), false),
        spec!(
            "tools.setBrush",
            "Set Brush",
            r##"{"preset":name?,"presetOccurrence":n?=0 (which of the presets named `preset`, 0 the first),"reset":bool?,…BrushSettings fields (camelCase, deep-merged; pose.overrideTiltX/Y:bool; pose.overrideTilt:legacy combined alias; opacity floors at 0.01)}"##,
            always,
            set_brush,
            true
        ),
    ]
}

/// Indexed Color and Bitmap paint with a 50 % opacity threshold: at or above, full paint with a hard
/// tip (flow and softness ignored); below, nothing. Dissolve keeps scattering by opacity and hardness (#17602).
/// A plain round tip is aliased, so its disc is as wide as its size wherever it lands, and coverage that pen
/// pressure lowers is all or nothing too, so no pixel snaps to an in-between table colour (#19259). The other
/// tips of [`paints_plain_discs`] were not measured and keep their coverage: a faint dab could lose every pixel.
/// A partly selected pixel paints where opacity × selection reaches 50 %, so an opacity from 50 % up stays as it
/// is for the renderer to multiply with the selection (#27097).
/// For the targets [`threshold_mode`] names; returns whether the threshold applies.
fn threshold_indexed_bitmap(brush: &mut BrushSettings) -> bool {
    if brush.mode == photocraft_color::BlendMode::Dissolve || brush.erase {
        return false;
    }
    if brush.opacity < 0.5 {
        brush.opacity = 0.0;
        brush.flow = 0.0;
    } else {
        brush.flow = 1.0;
    }
    brush.hardness = 1.0;
    if paints_plain_discs(brush) {
        brush.aliased = true;
        brush.threshold_opacity = true;
        // The smallest size under pen pressure was measured for the Pencil only.
        brush.pencil_pressure_floor_disabled = true;
    } else {
        brush.threshold_selection = Some(std::mem::replace(&mut brush.opacity, 1.0));
    }
    true
}

/// Whether every dab of `brush` is a plain round disc: a computed tip that no setting squashes, with no
/// Dual Brush, Texture or Wet Edges to thin its coverage. A Minimum Roundness of 100 % holds the Roundness
/// control and jitter at a full circle.
fn paints_plain_discs(brush: &BrushSettings) -> bool {
    use photocraft_paint::brush::Control;
    let sd = &brush.shape_dynamics;
    let squashed = sd.enabled
        && ((sd.roundness.is_active() && sd.roundness.minimum < 1.0) || sd.brush_projection || (sd.size.control == Control::PenTilt && sd.tilt_scale > 0.0));
    let thinned = brush.dual_brush.enabled || brush.texture.enabled || brush.wet_edges;
    matches!(&*brush.tip, TipShape::Round) && brush.roundness >= 1.0 && !squashed && !thinned
}

/// Threshold an RGB brush colour to pure black or pure white for a Bitmap document (#17601):
/// converts from the session's RGB working space to its Gray working space (relative colorimetric
/// with black point compensation), returning black when K >= 50 % and white otherwise.
/// For the default Dot Gain 20 % working gray, a 50 % dot gains 20 % to 70 % ink (linear
/// reflectance Y = 0.30); comparing in linear gray avoids the 0.001 midpoint drift of
/// `DotGain20Compat`'s single-gamma 1.732 fit (`0.5^1.732 = 0.30103`, which flips 149/255).
fn bitmap_threshold_color(s: &Session, c: [f32; 4]) -> [f32; 4] {
    use crate::color_cmds::ColorExt;
    use photocraft_color::ColorMode;
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    let dot_gain_20 = s.color().settings.working_gray == craft_cms::Builtin::DotGain20Compat.id();
    let (dst, cutoff) =
        if dot_gain_20 { (std::sync::Arc::new(craft_cms::builtin::linear_gray().clone()), 0.30) } else { (s.color().working(ColorMode::Grayscale), 0.5) };
    let gray = craft_cms::cached(&s.color().working(ColorMode::Rgb), &dst, opts)
        .ok()
        .and_then(|t| {
            let mut out = [0.0f32; 16];
            (t.eval(&[c[0], c[1], c[2]], &mut out).is_ok() && out[0].is_finite()).then(|| out[0].clamp(0.0, 1.0))
        })
        .unwrap_or_else(|| bitmap_gray_fallback(c, dot_gain_20));
    let bw = if gray <= cutoff { 0.0 } else { 1.0 };
    [bw, bw, bw, c[3]]
}

/// Indexed Color Eraser uses a 50 % opacity threshold: at or above, full paint of the nearest
/// background palette entry with a hard tip; below, nothing. Soft edges become a hard disc (#17683).
/// A selection level counts into the threshold: the renderer tests opacity × selection (#27097).
/// Only where the Eraser paints the background colour (`lock`: the Background or a layer that
/// cannot take transparency) on layer pixels (`table`). A transparent palette entry, masks and
/// channels, RGB/CMYK/Lab/Grayscale and Flow below 100 % (*not measured*) keep today's behaviour.
fn threshold_indexed_erase(mode: photocraft_color::ColorMode, table: Option<&photocraft_doc::ColorTable>, lock: bool, brush: &mut BrushSettings) {
    let opaque_table = table.is_some_and(|t| t.transparent.is_none());
    if mode != photocraft_color::ColorMode::Indexed || !brush.erase || !lock || !opaque_table || brush.flow < 1.0 {
        return;
    }
    brush.threshold_selection = Some(std::mem::replace(&mut brush.opacity, 1.0));
    brush.hardness = 1.0;
    // No anti-aliased edge: partial coverage would snap to other palette entries (#17683).
    brush.aliased = true;
}

/// The colour table painting on `p`'s target must stay inside: an Indexed Color document's, or
/// pure black/white for a Bitmap document (#17601), when the target is layer pixels (masks and
/// channels are gray, not indexed or bitmap).
fn paint_color_table(doc: &photocraft_doc::Document, p: &Value) -> Option<photocraft_doc::ColorTable> {
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    if !pixels {
        return None;
    }
    match doc.mode {
        photocraft_color::ColorMode::Indexed => doc.color_table.clone(),
        photocraft_color::ColorMode::Bitmap => Some(photocraft_doc::ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None }),
        _ => None,
    }
}

/// The colour `c` paints as in a document with `table` (see [`keep_in_color_table`]).
fn table_color(table: &photocraft_doc::ColorTable, c: [f32; 4]) -> [f32; 4] {
    let mut px = [c];
    if !table.colors.is_empty() {
        // The transparent slot's stored RGB is not a paint colour. Keep the other entries in
        // table order for nearest-colour ties; the quantizer's returned indices are unused.
        let colors: std::borrow::Cow<'_, [[u8; 3]]> = match table.transparent {
            Some(index) => std::borrow::Cow::Owned(table.colors.iter().enumerate().filter_map(|(i, c)| (i != usize::from(index)).then_some(*c)).collect()),
            None => std::borrow::Cow::Borrowed(&table.colors),
        };
        if colors.is_empty() {
            return [0.0; 4];
        }
        photocraft_algo::quantize::quantize(&mut px, 1, &colors, photocraft_algo::quantize::Dither::None, 0.0, table.transparent.map(usize::from));
    }
    let [c] = px;
    c
}

/// Map the pixels of `r` that the stroke changed (they differ from `pre`) to their nearest
/// colour-table entry, as the Indexed Color conversion does with no dither, so painting never
/// leaves the table (#8669). One tile at a time: a long stroke's bounds can span the canvas.
pub(crate) fn keep_in_color_table(table: &photocraft_doc::ColorTable, pre: &Surface, surf: &mut Surface, r: Rect) {
    if table.colors.is_empty() {
        return;
    }
    // Filter once per stroke update, not per pixel/tile. Transparency still controls binary
    // alpha, but its stored RGB must never win the opaque nearest-colour search (#17603).
    let colors: std::borrow::Cow<'_, [[u8; 3]]> = match table.transparent {
        Some(index) => std::borrow::Cow::Owned(table.colors.iter().enumerate().filter_map(|(i, c)| (i != usize::from(index)).then_some(*c)).collect()),
        None => std::borrow::Cow::Borrowed(&table.colors),
    };
    let fmt = surf.format();
    let n = fmt.channels();
    let mut enc = [0.0f32; 8];
    for tc in r.tiles() {
        let t = tc.rect().intersect(&r);
        if t.is_empty() || !surf.has_tiles_in(t) {
            continue;
        }
        let (before, mut data) = (pre.read_region(t), surf.read_region(t));
        if colors.is_empty() {
            // A table containing only transparency has no colour the Brush can paint.
            surf.write_region(t, &before);
            continue;
        }
        let (mut changed, mut px) = (Vec::new(), Vec::new());
        for (i, (q, b)) in data.chunks_exact(n).zip(before.chunks_exact(n)).enumerate() {
            if q != b {
                changed.push(i);
                px.push(photocraft_raster::to_rgba(&fmt, q));
            }
        }
        if px.is_empty() {
            continue;
        }
        let w = px.len();
        photocraft_algo::quantize::quantize(&mut px, w, &colors, photocraft_algo::quantize::Dither::None, 0.0, table.transparent.map(usize::from));
        let mut mapped = changed.into_iter().zip(px).peekable();
        for (i, q) in data.chunks_exact_mut(n).enumerate() {
            if let Some((_, c)) = mapped.next_if(|(j, _)| *j == i) {
                photocraft_raster::from_rgba_into(&fmt, c, &mut enc);
                q.iter_mut().zip(enc).for_each(|(d, v)| *d = v);
            }
        }
        surf.write_region(t, &data);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../pencil_opacity_step_tests.rs"]
mod pencil_opacity_step_tests;

#[cfg(test)]
#[path = "../pencil_behind_clear_refused_stroke_tests.rs"]
mod pencil_behind_clear_refused_stroke_tests;

#[cfg(test)]
#[path = "../pencil_indexed_transparent_paint_tests.rs"]
mod pencil_indexed_transparent_paint_tests;

#[cfg(test)]
#[path = "../pencil_behind_clear_channel_target_tests.rs"]
mod pencil_behind_clear_channel_target_tests;

#[cfg(test)]
#[path = "brush_indexed_transparent_slot_tests.rs"]
mod brush_indexed_transparent_slot_tests;

#[cfg(test)]
#[path = "brush_bitmap_threshold_tests.rs"]
mod brush_bitmap_threshold_tests;

#[cfg(test)]
#[path = "../pencil_auto_erase_channel_target_tests.rs"]
mod pencil_auto_erase_channel_target_tests;

#[cfg(test)]
#[path = "../pencil_native_channel_multiply_tests.rs"]
mod pencil_native_channel_multiply_tests;

#[cfg(test)]
#[path = "../pencil_duotone_grey_tests.rs"]
mod pencil_duotone_grey_tests;

#[cfg(test)]
#[path = "../color_and_alpha_target_tests.rs"]
mod color_and_alpha_target_tests;

#[cfg(test)]
#[path = "../pencil_color_channel_grey_tests.rs"]
mod pencil_color_channel_grey_tests;

#[cfg(test)]
#[path = "../eraser_multichannel_tests.rs"]
mod eraser_multichannel_tests;

#[cfg(test)]
#[path = "../pencil_multichannel_tone_tests.rs"]
mod pencil_multichannel_tone_tests;

#[cfg(test)]
#[path = "../ink_channel_polarity_tests.rs"]
mod ink_channel_polarity_tests;

#[cfg(test)]
#[path = "../ink_channel_grey_level_tests.rs"]
mod ink_channel_grey_level_tests;

#[cfg(test)]
#[path = "../eraser_block_sweep_tests.rs"]
mod eraser_block_sweep_tests;

#[cfg(test)]
#[path = "../pencil_mask_level_non_rgb_tests.rs"]
mod pencil_mask_level_non_rgb_tests;

#[cfg(test)]
#[path = "../pencil_mask_level_rgb_tests.rs"]
mod pencil_mask_level_rgb_tests;

#[cfg(test)]
#[path = "../pencil_one_channel_level_modes_tests.rs"]
mod pencil_one_channel_level_modes_tests;

#[cfg(test)]
#[path = "../eraser_block_high_zoom_tests.rs"]
mod eraser_block_high_zoom_tests;

#[cfg(test)]
#[path = "../pencil_rim_hardness_tests.rs"]
mod pencil_rim_hardness_tests;

#[cfg(test)]
#[path = "../quick_mask_multichannel_level_tests.rs"]
mod quick_mask_multichannel_level_tests;

#[cfg(test)]
#[path = "../eraser_block_smoothing_tests.rs"]
mod eraser_block_smoothing_tests;

#[cfg(test)]
#[path = "../brush_mask_gray_level_tests.rs"]
mod brush_mask_gray_level_tests;

#[cfg(test)]
#[path = "../brush_color_channel_tests.rs"]
mod brush_color_channel_tests;

#[cfg(test)]
mod define_brush_spacing_tests;

#[cfg(test)]
#[path = "brush_indexed_bitmap_width_tests.rs"]
mod brush_indexed_bitmap_width_tests;

#[cfg(test)]
#[path = "../eraser_mask_hidden_parent_group_tests.rs"]
mod eraser_mask_hidden_parent_group_tests;

#[cfg(test)]
#[path = "../eraser_mask_gray_level_tests.rs"]
mod eraser_mask_gray_level_tests;

#[cfg(test)]
#[path = "../eraser_mask_level_non_rgb_tests.rs"]
mod eraser_mask_level_non_rgb_tests;

#[cfg(test)]
#[path = "../eraser_group_filter_mask_level_tests.rs"]
mod eraser_group_filter_mask_level_tests;

#[cfg(test)]
#[path = "color_replacement_modes_tests.rs"]
mod color_replacement_modes_tests;

#[cfg(test)]
#[path = "color_replacement_cmyk_tests.rs"]
mod color_replacement_cmyk_tests;

#[cfg(test)]
mod mixer_live_tests;

#[cfg(test)]
#[path = "color_replacement_history_name_tests.rs"]
mod color_replacement_history_name_tests;

#[cfg(test)]
#[path = "color_replacement_channel_target_tests.rs"]
mod color_replacement_channel_target_tests;

#[cfg(test)]
#[path = "brush_cmds/define_brush_empty_area_tests.rs"]
mod define_brush_empty_area_tests;
#[cfg(test)]
mod define_brush_merged_source_tests;

#[cfg(test)]
mod define_brush_no_selection_tests;

#[cfg(test)]
mod define_brush_color_density_tests;

#[cfg(test)]
mod define_brush_untagged_working_rgb_tests;

#[cfg(test)]
mod define_brush_working_gray_tests;

#[cfg(test)]
mod filter_mask_stroke_tests;

#[cfg(test)]
#[path = "brush_preset_same_name_tests.rs"]
mod brush_preset_same_name_tests;
#[cfg(test)]
mod define_brush_duplicate_name_tests;
#[cfg(test)]
#[path = "../eraser_indexed_threshold_tests.rs"]
mod eraser_indexed_threshold_tests;

#[cfg(test)]
mod define_brush_size_limit_tests;

#[cfg(test)]
#[path = "brush_indexed_command_modes_tests.rs"]
mod brush_indexed_command_modes_tests;

#[cfg(test)]
mod define_brush_mask_target_tests;

#[cfg(test)]
#[path = "../eraser_duotone_grey_level_tests.rs"]
mod eraser_duotone_grey_level_tests;

#[cfg(test)]
#[path = "../eraser_grayscale_profile_level_tests.rs"]
mod eraser_grayscale_profile_level_tests;

#[cfg(test)]
#[path = "../eraser_color_channel_tests.rs"]
mod eraser_color_channel_tests;

#[cfg(test)]
mod define_brush_adjustment_icon_tests;

#[cfg(test)]
mod define_brush_native_gray_tests;

#[cfg(test)]
mod define_brush_native_gray_fallback_tests;

#[cfg(test)]
mod define_brush_native_style_gray_tests;

#[cfg(test)]
mod define_brush_native_gradient_gray_tests;

#[cfg(test)]
mod define_brush_native_remaining_gray_tests;

#[cfg(test)]
#[path = "brush_indexed_threshold_opacity_tests.rs"]
mod brush_indexed_threshold_opacity_tests;

#[cfg(test)]
mod define_brush_channel_target_tests;

#[cfg(test)]
mod preset_tool_options_tests {
    use serde_json::json;

    #[test]
    fn preset_commands_keep_options_without_history_and_honor_explicit_tool_capture() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        let history = s.active().unwrap().history.past_len();
        for pressure in [false, true] {
            s.execute(
                "tools.setBrush",
                json!({"size": 83, "mode": "Multiply", "opacity": 0.5, "flow": 0.6,
                "pressureSize": pressure, "pressureOpacity": !pressure}),
            )
            .unwrap();
            for name in ["Grass", "Hard Round", "Chalk"] {
                for _ in 0..2 {
                    s.execute("tools.setBrush", json!({"preset": name})).unwrap();
                    let b = &s.tools.brush;
                    assert_eq!(
                        (b.mode, b.opacity, b.flow, b.pressure_size, b.pressure_opacity),
                        (photocraft_color::BlendMode::Multiply, 0.5, 0.6, pressure, !pressure),
                        "{name}"
                    );
                    assert_eq!(s.active().unwrap().history.past_len(), history);
                }
            }
        }
        s.execute("brush.presets.save", json!({"name": "With tool options", "toolSettings": true})).unwrap();
        s.execute("tools.setBrush", json!({"mode": "Normal", "opacity": 0.9, "flow": 0.8, "pressureSize": false, "pressureOpacity": true})).unwrap();
        s.execute("tools.setBrush", json!({"preset": "With tool options"})).unwrap();
        let b = &s.tools.brush;
        assert_eq!((b.mode, b.opacity, b.flow, b.pressure_size, b.pressure_opacity), (photocraft_color::BlendMode::Multiply, 0.5, 0.6, true, false));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }

    #[test]
    fn defining_a_brush_keeps_smoothing_and_locked_sections() {
        // The review of photocraft#23118's fix: Smoothing and a locked section stay the tool's when the
        // defined tip becomes the current brush, as when the preset is picked later.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        s.edit("setup", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(4, 4, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
        let mut current = (*s.tools.brush).clone();
        current.smoothing.amount = 0.4;
        current.smoothing.pulled_string = true;
        current.texture.enabled = true;
        current.locks.texture = true;
        *s.tools.brush = current.clone();
        s.execute("brush.defineFromSelection", json!({"name": "Defined"})).unwrap();
        let b = &s.tools.brush;
        assert!(matches!(&*b.tip, photocraft_paint::TipShape::Sampled(_)), "the defined tip is the current brush");
        assert_eq!(b.smoothing, current.smoothing, "Smoothing stays the tool's");
        assert_eq!((b.locks.texture, b.texture.enabled), (true, true), "the locked Texture section stays");
        assert_eq!(b.size, s.tools.presets.iter().find(|p| p.name == "Defined").unwrap().brush.size, "the new tip keeps its own size");
    }

    #[test]
    fn defining_a_brush_keeps_tool_options_at_once() {
        // photocraft#23118: the defined tip becomes the current brush the moment it is made, and the
        // options bar keeps its Mode, Opacity, Flow and pressure toggles then too.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        s.edit("setup", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(4, 4, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
        let toggled = !s.tools.brush.pressure_size;
        s.execute("tools.setBrush", json!({"mode": "Multiply", "opacity": 0.5, "flow": 0.6, "pressureSize": toggled})).unwrap();
        let before = s.tools.brush.clone();
        s.execute("brush.defineFromSelection", json!({"name": "Defined"})).unwrap();
        let b = &s.tools.brush;
        assert!(matches!(&*b.tip, photocraft_paint::TipShape::Sampled(_)), "the defined tip is the current brush");
        assert_eq!(
            (b.mode, b.opacity, b.flow, b.pressure_size, b.pressure_opacity),
            (before.mode, before.opacity, before.flow, before.pressure_size, before.pressure_opacity),
            "the options bar keeps its tool settings"
        );
    }

    #[test]
    fn picking_a_defined_brush_keeps_tool_options() {
        // photocraft#20095: Define Brush Preset has no capture boxes, so its preset must not
        // carry the sampled brush's Mode, Opacity, Flow and pressure toggles into later picks.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        s.edit("setup", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(4, 4, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
        s.execute("brush.defineFromSelection", json!({"name": "Defined"})).unwrap();
        let defined = s.tools.brush.clone();
        s.execute("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
        s.execute("tools.setBrush", json!({"mode": "Multiply", "opacity": 0.5, "flow": 0.6, "pressureSize": !defined.pressure_size})).unwrap();
        s.execute("tools.setBrush", json!({"preset": "Defined"})).unwrap();
        let b = &s.tools.brush;
        assert_eq!(
            (b.mode, b.opacity, b.flow, b.pressure_size),
            (photocraft_color::BlendMode::Multiply, 0.5, 0.6, !defined.pressure_size),
            "the defined preset's own options differ: {:?}",
            (defined.mode, defined.opacity, defined.flow)
        );
        assert!(matches!(&*b.tip, photocraft_paint::TipShape::Sampled(_)), "the defined tip still applies");
    }

    #[test]
    fn updating_a_built_in_with_tool_settings_brings_its_opacity_back_on_pick() {
        let mut s = crate::session();
        s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        s.execute("tools.setBrush", json!({"opacity": 0.5})).unwrap();
        let r = s.execute("brush.presets.update", json!({})).unwrap();
        assert_eq!(r["toolSettings"], false, "without the flag a built-in keeps not capturing tool options, and says so");
        let r = s.execute("brush.presets.update", json!({"toolSettings": true})).unwrap();
        assert_eq!(r["toolSettings"], true);
        s.execute("tools.setBrush", json!({"preset": "Hard Round"})).unwrap();
        s.execute("tools.setBrush", json!({"opacity": 0.9})).unwrap();
        s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        assert_eq!(s.tools.brush.opacity, 0.5);
    }

    #[test]
    fn update_rejects_a_non_boolean_tool_settings_and_leaves_the_preset_alone() {
        let mut s = crate::session();
        s.execute("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
        let before = s.tools.presets.iter().find(|x| x.name == "Chalk").unwrap().brush.clone();
        s.execute("tools.setBrush", json!({"opacity": 0.5})).unwrap();
        let err = s.execute("brush.presets.update", json!({"toolSettings": "false"})).unwrap_err();
        assert!(matches!(err, crate::EngineError::BadParams { .. }), "{err:?}");
        let pr = s.tools.presets.iter().find(|x| x.name == "Chalk").unwrap();
        assert_eq!(pr.brush, before, "a rejected update must not overwrite the preset's brush");
        assert!(pr.builtin);
    }
}

#[cfg(test)]
#[path = "../eraser_bitmap_fallback_tests.rs"]
mod eraser_bitmap_fallback_tests;

#[cfg(test)]
#[path = "../pencil_lab_out_of_srgb_tests.rs"]
mod pencil_lab_out_of_srgb_tests;

#[cfg(test)]
#[path = "brush_preset_include_pattern_tests.rs"]
mod brush_preset_include_pattern_tests;
