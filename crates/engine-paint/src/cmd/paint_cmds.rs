//! Paint helpers: Paint Bucket, Outline Fill and Gradient tool.

use photocraft_algo::paint::{FillMode, GradientShape, bucket_fill_inks, bucket_fill_region_inks, paint_gradient};
use photocraft_algo::selection::Region;
use photocraft_color::{ColorMode, SampleType};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, parse_blend};
use crate::presets::gradients;
use crate::{EngineError, Result, Session};

fn f(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}
fn b(p: &Value, k: &str, d: bool) -> bool {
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
                (Some(r), Some(g), Some(b)) => [r, g, b, c(6).unwrap_or(1.0)],
                _ => d,
            }
        }
        _ => d,
    }
}
fn point(p: &Value, k: &str) -> Option<(f32, f32)> {
    let a = p.get(k)?.as_array()?;
    Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))
}

/// `opacity` (1..100 %) as a coverage in 0.01..=1, clamped like the Magic Eraser's: a value
/// above 1 would overshoot the blend (#4167).
fn opacity(p: &Value, cmd: &str) -> Result<f32> {
    Ok(crate::eraser_cmds::number(p, cmd, "opacity", 100.0, 1.0..=100.0)? as f32 / 100.0)
}

/// The `mode` of `cmd`: a blend mode (not Pass Through, a group's), `behind`, or `clear` where
/// `clear` is true (the Paint Bucket's; the Classic gradient's list has no Clear, #12011).
fn fill_mode(p: &Value, cmd: &str, clear: bool) -> Result<FillMode> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    match p.get("mode") {
        None | Some(Value::Null) => Ok(FillMode::Blend(photocraft_color::BlendMode::Normal)),
        Some(Value::String(m)) if clear && m.eq_ignore_ascii_case("clear") => Ok(FillMode::Clear),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("behind") => Ok(FillMode::Behind),
        Some(Value::String(m)) => parse_blend(m)
            .filter(|m| *m != photocraft_color::BlendMode::PassThrough)
            .map(FillMode::Blend)
            .ok_or_else(|| bad(format!("unknown blend mode `{m}`"))),
        Some(v) if clear => Err(bad(format!("`mode` must be a blend mode name, `behind` or `clear`, not {v}"))),
        Some(v) => Err(bad(format!("`mode` must be a blend mode name or `behind`, not {v}"))),
    }
}

/// The reference's alert for a Paint Bucket click in a Bitmap document (#12536).
pub const BITMAP_REFUSAL: &str = "Could not use the paint bucket because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

fn bucket(s: &mut Session, p: &Value) -> Result<Value> {
    let fg = s.tools.foreground;
    let c = color(p.get("color"), fg);
    let (x, y) = (f(p, "x", 0.0).floor() as i32, f(p, "y", 0.0).floor() as i32);
    let (tol, contiguous, aa) = (f(p, "tolerance", 32.0), b(p, "contiguous", true), b(p, "antiAlias", true));
    let opacity = opacity(p, "paint.bucket")?;
    let mode = fill_mode(p, "paint.bucket", true)?;
    let all = b(p, "sampleAllLayers", false) && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    // Before the region, the target and the document copy: a Bitmap click changes nothing.
    if s.active().is_some_and(|d| d.doc.mode == photocraft_color::ColorMode::Bitmap) {
        return Err(EngineError::Other(BITMAP_REFUSAL.into()));
    }
    // Other visible layers can define the region, but the fill still writes only to the target.
    let region = if all {
        let (area, img) = crate::selection_cmds::sample_rgba8(s, true)?;
        let region = photocraft_algo::selection::wand_region(&img, area, (x, y), tol, contiguous, aa);
        drop(img);
        region
    } else {
        None
    };
    // Fill source: foreground colour (default) or a pattern (the Paint Bucket "Fill" dropdown).
    let source = p.get("contents").or_else(|| p.get("source")).and_then(Value::as_str).unwrap_or("foreground");
    let pattern = if source == "pattern" {
        let pat = crate::pattern_cmds::resolve_param(s, "paint.bucket", p)?;
        // Through the grey profile where Edit › Fill and a pattern fill layer paint so (#14975).
        use photocraft_compose::pattern::PatternSpace;
        let space = s.active().map_or(PatternSpace::Mode(photocraft_color::ColorMode::Rgb), |d| PatternSpace::of_pixels(&d.doc));
        let tile = photocraft_compose::pattern::Tile::new_in(&pat, space)
            .ok_or_else(|| EngineError::BadParams { cmd: "paint.bucket".into(), msg: "the pattern is empty or too large to paint".into() })?;
        let (scale, angle, _, phase) = crate::pattern_cmds::placement("paint.bucket", p)?;
        Some((tile, scale, angle, phase))
    } else {
        None
    };
    // A foreground picked as CMYK fills a CMYK document with the picked inks (#4196).
    let inks = if source != "foreground" {
        None
    } else if p.get("color").is_none_or(Value::is_null) {
        s.tools.picked_role_cmyk(0)
    } else {
        s.tools.matching_cmyk([c[0], c[1], c[2]])
    }
    .filter(|_| c[3] >= 1.0 && pattern.is_none());
    let layer = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|st| st.active_layer) };
    // A click off the canvas, or on a pixel the selection leaves out, fills nothing and adds no
    // history state (#12535). A partly selected pixel still fills, clipped to the selection.
    let fills_nothing =
        s.active().is_some_and(|d| !d.doc.bounds().contains(x, y) || d.doc.selection.as_ref().is_some_and(|m| m.sample_channel(x, y, 0) <= 0.0));
    if fills_nothing {
        // The target's refusals (a locked layer, a missing mask) stay errors: it is resolved on a copy.
        let mut probe = (*s.active().ok_or(EngineError::NoDocument)?.doc).clone();
        crate::channel_cmds::target_surface(&mut probe, layer, p)?;
        return Ok(json!({ "filled": false }));
    }
    let filled = s.edit("Paint Bucket", |doc, _| {
        let area = doc.bounds();
        let sel = doc.selection.clone();
        let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
        let ok = if all && region.is_none() {
            false
        } else if let Some((tile, scale, angle, phase)) = &pattern {
            // Render the pattern over the canvas once, then sample it at each filled pixel.
            let place = photocraft_compose::pattern::Placement::new(photocraft_geom::Rect::EMPTY, false, *phase, *scale, *angle);
            let rendered = photocraft_compose::pattern::render(tile, &place, area);
            let w = area.width() as usize;
            let src = |px: i32, py: i32| rendered[(py - area.y0) as usize * w + (px - area.x0) as usize];
            if let Some(region) = &region {
                bucket_fill_region_inks(surf, region, opacity, sel.as_ref(), lock, src, None, mode);
                true
            } else {
                bucket_fill_inks(surf, area, (x, y), tol, contiguous, aa, opacity, sel.as_ref(), lock, src, None, mode)
            }
        } else if let Some(region) = &region {
            bucket_fill_region_inks(surf, region, opacity, sel.as_ref(), lock, |_, _| c, inks, mode);
            true
        } else {
            bucket_fill_inks(surf, area, (x, y), tol, contiguous, aa, opacity, sel.as_ref(), lock, |_, _| c, inks, mode)
        };
        surf.prune();
        Ok(ok)
    })?;
    Ok(json!({ "filled": filled }))
}

/// Outline Fill (#13506): fills the polygon `points` (document pixels, even-odd, as the Lasso
/// selects it) with the foreground colour on the target, as one history step, without making
/// or changing a selection. The active selection still clips the fill, as it clips the Paint
/// Bucket's. `erase` clears the enclosed area instead. `source: "average"` fills with the average
/// colour of what `sampleLayer` shows inside the outline (default: the layer being filled).
/// `style` strokes the outline (`strokeWidth`, `strokeLocation`, as Edit › Stroke) instead of or
/// after filling it, `feather` softens both, and `newLayer` paints on a new layer above the
/// target, which becomes active, in the same history step.
fn outline_fill(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "paint.outlineFill";
    let bad = |msg: &str| EngineError::BadParams { cmd: CMD.into(), msg: msg.into() };
    // A malformed entry refuses the outline rather than dropping out of it.
    let pair = |q: &Value| match q.as_array().map(Vec::as_slice) {
        Some([x, y]) => {
            let (x, y) = (x.as_f64()? as f32, y.as_f64()? as f32);
            (x.is_finite() && y.is_finite()).then_some((x, y))
        }
        _ => None,
    };
    let pts: Vec<(f32, f32)> = p
        .get("points")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|q| pair(q).ok_or_else(|| bad("every point must be a pair of finite numbers"))).collect::<Result<_>>())
        .transpose()?
        .unwrap_or_default();
    if pts.len() < 3 {
        return Err(bad("needs at least 3 points"));
    }
    let opacity = opacity(p, CMD)?;
    let mode = if b(p, "erase", false) { FillMode::Clear } else { fill_mode(p, CMD, true)? };
    let anti_alias = b(p, "antiAlias", true);
    let average = match p.get("source") {
        None | Some(Value::Null) => false,
        Some(Value::String(v)) if v == "foreground" => false,
        Some(Value::String(v)) if v == "average" => true,
        Some(v) => return Err(bad(&format!("unknown source {v} (foreground|average)"))),
    };
    // Average reads the layer being filled unless asked otherwise, unlike the Eyedropper's default.
    let which = if p.get("sampleLayer").is_none_or(Value::is_null) {
        crate::sample_cmds::SampleLayers::Current
    } else {
        crate::sample_cmds::layers_param(CMD, p)?
    };
    let (fill, stroke) = match p.get("style") {
        None | Some(Value::Null) => (true, false),
        Some(Value::String(v)) if v == "fill" => (true, false),
        Some(Value::String(v)) if v == "stroke" => (false, true),
        Some(Value::String(v)) if v == "fillStroke" => (true, true),
        Some(v) => return Err(bad(&format!("unknown style {v} (fill|stroke|fillStroke)"))),
    };
    // Whole pixels, rounded up, as Edit › Stroke draws them.
    let width = crate::eraser_cmds::number(p, CMD, "strokeWidth", 3.0, 1.0..=250.0)?.ceil() as usize;
    let location = match p.get("strokeLocation") {
        None | Some(Value::Null) => StrokeAt::Center,
        Some(Value::String(v)) if v == "inside" => StrokeAt::Inside,
        Some(Value::String(v)) if v == "center" => StrokeAt::Center,
        Some(Value::String(v)) if v == "outside" => StrokeAt::Outside,
        Some(v) => return Err(bad(&format!("unknown strokeLocation {v} (inside|center|outside)"))),
    };
    let feather = crate::eraser_cmds::number(p, CMD, "feather", 0.0, 0.0..=250.0)? as f32;
    let new_layer = b(p, "newLayer", false);
    if new_layer && mode == FillMode::Clear {
        return Err(bad("erasing cannot make a new layer"));
    }
    // Clear erases to transparency, which only a layer's pixels have: a mask or a channel would keep its values and
    // still record a step.
    if mode == FillMode::Clear && crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Err(EngineError::Other(OUTLINE_CLEAR_REFUSAL.into()));
    }
    let c = color(p.get("color"), s.tools.foreground);
    if s.active().is_some_and(|d| d.doc.mode == ColorMode::Bitmap) {
        return Err(EngineError::Other(OUTLINE_BITMAP_REFUSAL.into()));
    }
    // A foreground picked as CMYK fills a CMYK document with the picked inks, as the bucket does.
    let inks = if p.get("color").is_none_or(Value::is_null) { s.tools.picked_role_cmyk(0) } else { s.tools.matching_cmyk([c[0], c[1], c[2]]) }
        .filter(|_| c[3] >= 1.0);
    // Fill & Stroke strokes with the background colour; Stroke alone with the fill's (`None`).
    let stroke_paint = match p.get("strokeColor") {
        Some(v) if !v.is_null() => {
            let sc = color(Some(v), s.tools.background);
            Some((sc, s.tools.matching_cmyk([sc[0], sc[1], sc[2]]).filter(|_| sc[3] >= 1.0)))
        }
        _ if fill => Some((s.tools.background, s.tools.picked_role_cmyk(1))),
        _ => None,
    };
    let layer = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|st| st.active_layer) };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let inside = outline_region(&pts, doc.bounds(), anti_alias);
    let (fill_region, stroke_region) =
        if stroke || feather > 0.0 { outline_masks(&pts, doc.bounds(), anti_alias, fill, stroke.then_some((width, location)), feather) } else { (inside.clone(), None) };
    let clip = |r: Option<Region>| r.filter(|r| doc.selection.as_ref().is_none_or(|m| overlaps(r, m)));
    let (fill_region, stroke_region) = (clip(fill_region), clip(stroke_region));
    // An outline that covers no canvas pixel, or none the selection takes in, fills nothing and
    // adds no history state, as a Paint Bucket click outside the selection does (#12535).
    if fill_region.is_none() && stroke_region.is_none() {
        if !new_layer {
            // The target's refusals (a locked layer, a missing mask) stay errors: it is resolved on a copy.
            let mut probe = (**doc).clone();
            crate::channel_cmds::target_surface(&mut probe, layer, p)?;
        }
        return Ok(json!({ "filled": false }));
    }
    let (c, inks) = if average && mode != FillMode::Clear {
        // Each pixel counts as much as the outline covers it (unfeathered), clipped by the selection.
        let sel = doc.selection.as_ref();
        let avg = inside
            .as_ref()
            .and_then(|r| crate::sample_cmds::average_over(doc, layer, which, r.bbox, |x, y| r.at(x, y) * sel.map_or(1.0, |m| m.sample_channel(x, y, 0))))
            .ok_or_else(|| EngineError::Other(OUTLINE_AVERAGE_EMPTY.into()))?;
        ([avg[0], avg[1], avg[2], 1.0], None)
    } else {
        (c, inks)
    };
    let (sc, stroke_inks) = stroke_paint.unwrap_or((c, inks));
    let pixels = Value::Null;
    let made = s.edit("Outline Fill", |doc, active| {
        let sel = doc.selection.clone();
        let (target, tp) = if new_layer {
            let l = photocraft_doc::Layer::raster(doc.next_layer_name("Layer"), doc.pixel_format());
            let id = crate::layer_place::insert_new(doc, layer, l, crate::layer_place::Place::Auto);
            *active = Some(id);
            (Some(id), &pixels)
        } else {
            (layer, p)
        };
        let (surf, lock) = crate::channel_cmds::target_surface(doc, target, tp)?;
        if let Some(r) = &fill_region {
            bucket_fill_region_inks(surf, r, opacity, sel.as_ref(), lock, |_, _| c, inks, mode);
        }
        if let Some(r) = &stroke_region {
            bucket_fill_region_inks(surf, r, opacity, sel.as_ref(), lock, |_, _| sc, stroke_inks, mode);
        }
        surf.prune();
        Ok(target.filter(|_| new_layer))
    })?;
    Ok(match made {
        Some(id) => json!({ "filled": true, "layer": id.0 }),
        None => json!({ "filled": true }),
    })
}

/// Where the outline's stroke lies, as Edit › Stroke's Location.
#[derive(Clone, Copy)]
enum StrokeAt {
    Inside,
    Center,
    Outside,
}

/// The fill and stroke coverage of polygon `pts` on `canvas`, each feathered by `feather` px, or
/// `None` where it covers no canvas pixel. Worked on a window reaching past the canvas, so an
/// outline that leaves it is stroked along its own edge, not the canvas's.
fn outline_masks(pts: &[(f32, f32)], canvas: Rect, anti_alias: bool, fill: bool, stroke: Option<(usize, StrokeAt)>, feather: f32) -> (Option<Region>, Option<Region>) {
    use photocraft_algo::selection as sel;
    // Whole-pixel bands: Center puts the odd pixel inside, as Edit › Stroke does.
    let (out_px, in_px) = match stroke {
        Some((w, StrokeAt::Inside)) => (0, w),
        Some((w, StrokeAt::Outside)) => (w, 0),
        Some((w, StrokeAt::Center)) => (w / 2, w.div_ceil(2)),
        None => (0, 0),
    };
    let margin = (out_px.max(in_px) + sel::feather_reach(feather) + 2) as i32;
    let grow = |r: Rect| Rect::new(r.x0 - margin, r.y0 - margin, r.x1 + margin, r.y1 + margin);
    let reach = grow(canvas);
    let (lo, hi) = pts.iter().fold(((f32::INFINITY, f32::INFINITY), (f32::NEG_INFINITY, f32::NEG_INFINITY)), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    // Clamped before the cast, so a point far off the canvas can't wrap.
    let cx = |v: f32| v.clamp(reach.x0 as f32, reach.x1 as f32) as i32;
    let cy = |v: f32| v.clamp(reach.y0 as f32, reach.y1 as f32) as i32;
    let window = grow(Rect::new(cx(lo.0.floor()), cy(lo.1.floor()), cx(hi.0.ceil()), cy(hi.1.ceil()))).intersect(&reach);
    let area = window.intersect(&canvas);
    if area.is_empty() {
        return (None, None);
    }
    let (w, h) = (window.width() as usize, window.height() as usize);
    let cov = sel::polygon(pts, window, anti_alias);
    let soften = |m: Vec<f32>| if feather > 0.0 { sel::feather(&m, w, h, feather) } else { m };
    let crop = |m: Vec<f32>| {
        let mask: Vec<u8> = (area.y0..area.y1)
            .flat_map(|y| (area.x0..area.x1).map(move |x| (y, x)))
            .map(|(y, x)| {
                let v = m.get((y - window.y0) as usize * w + (x - window.x0) as usize).copied().unwrap_or(0.0);
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            })
            .collect();
        mask.iter().any(|&v| v > 0).then_some(Region { bbox: area, mask })
    };
    let band = stroke.map(|_| {
        // As Edit › Stroke: a hard outline strokes hard (inside measured to width + ½ from the
        // edge), an anti-aliased one keeps soft edges.
        let hard = cov.iter().all(|v| *v <= 0.0 || *v >= 1.0);
        let in_r = if hard && in_px > 0 { in_px as f32 - 0.5 } else { in_px as f32 };
        let mut outer = sel::expand(&cov, w, h, out_px as f32);
        let mut inner = sel::contract(&cov, w, h, in_r);
        if hard {
            outer.iter_mut().for_each(|v| *v = if *v > 0.0 { 1.0 } else { 0.0 });
            inner.iter_mut().for_each(|v| *v = if *v >= 1.0 { 1.0 } else { 0.0 });
        }
        outer.iter().zip(&inner).map(|(o, i)| (o - i).clamp(0.0, 1.0)).collect::<Vec<f32>>()
    });
    let filled = if fill { crop(soften(cov)) } else { None };
    (filled, band.and_then(|b| crop(soften(b))))
}

/// The Outline Fill's alert in a Bitmap document, worded as the Paint Bucket's.
pub const OUTLINE_BITMAP_REFUSAL: &str = "Could not use the outline fill because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// Clear with a mask, an alpha channel or the Quick Mask targeted: they have no transparency to erase to.
pub const OUTLINE_CLEAR_REFUSAL: &str = "Could not use the outline fill because Clear only erases a layer's pixels. Target the layer's pixels, or fill with black instead.";

/// Average over an outline with nothing opaque inside it (on an empty layer, say): there is no
/// colour to fill with, so nothing changes.
pub const OUTLINE_AVERAGE_EMPTY: &str = "Could not fill with the average color because there are no pixels inside the outline. Turn on All Layers to average what you see.";

/// The coverage of polygon `pts` over the canvas pixels its bounding box spans, or `None` when it
/// covers none. Rasterised against the whole `canvas`, so its edges match a Lasso selection's.
fn outline_region(pts: &[(f32, f32)], canvas: Rect, anti_alias: bool) -> Option<Region> {
    let (lo, hi) = pts.iter().fold(((f32::INFINITY, f32::INFINITY), (f32::NEG_INFINITY, f32::NEG_INFINITY)), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    // Clamped to the canvas before the cast, so a point far off it can't wrap.
    let cx = |v: f32| v.clamp(canvas.x0 as f32, canvas.x1 as f32) as i32;
    let cy = |v: f32| v.clamp(canvas.y0 as f32, canvas.y1 as f32) as i32;
    let window = Rect::new(cx(lo.0.floor()), cy(lo.1.floor()), cx(hi.0.ceil()), cy(hi.1.ceil())).intersect(&canvas);
    if window.is_empty() {
        return None;
    }
    let coverage = photocraft_algo::selection::polygon_window(pts, canvas, window, anti_alias);
    let mask: Vec<u8> = coverage.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    mask.iter().any(|&v| v > 0).then_some(Region { bbox: window, mask })
}

/// Whether any pixel `region` covers is at least partly selected in `selection`.
fn overlaps(region: &Region, selection: &photocraft_raster::Surface) -> bool {
    let w = region.bbox.width() as usize;
    region.mask.iter().enumerate().any(|(i, &v)| {
        let (x, y) = (region.bbox.x0 + (i % w) as i32, region.bbox.y0 + (i / w) as i32);
        v > 0 && selection.sample_channel(x, y, 0) > 0.0
    })
}

fn gradient(s: &mut Session, p: &Value) -> Result<Value> {
    let from = point(p, "from").ok_or_else(|| EngineError::BadParams { cmd: "paint.gradient".into(), msg: "missing from".into() })?;
    let to = point(p, "to").ok_or_else(|| EngineError::BadParams { cmd: "paint.gradient".into(), msg: "missing to".into() })?;
    let shape = match p.get("style").and_then(Value::as_str).unwrap_or("linear") {
        "radial" => GradientShape::Radial,
        "angle" => GradientShape::Angle,
        "reflected" => GradientShape::Reflected,
        "diamond" => GradientShape::Diamond,
        _ => GradientShape::Linear,
    };
    let (fg, bg) = (s.tools.foreground, s.tools.background);
    // A preset (`gradient`), explicit `stops`, or the current gradient (Gradients panel); the
    // legacy `colors` list spaces its colours evenly. Explicit `transparency` applies to all.
    let stops: Vec<(f32, [f32; 4])> = match gradients::tool_stops(s, p)? {
        Some(st) => st,
        None => {
            let colors: Vec<[f32; 4]> =
                p.get("colors").and_then(Value::as_array).map(|a| a.iter().map(|v| color(Some(v), fg)).collect()).unwrap_or_else(|| vec![fg, bg]);
            let n = colors.len();
            let cs = colors.into_iter().enumerate().map(|(i, c)| (if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 }, c)).collect();
            gradients::apply_opacity(cs, &gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default())
        }
    };
    // Photoshop's interpolation (`method`, with `smoothness` 0..=100, default 100) baked into dense
    // stops, as for Gradient Overlay: Photoshop 27.11's Classic black → white is 0.037 at t = 1/16
    // where straight stops give 0.0625.
    let method_param = p.get("method");
    let method = method_param.and_then(Value::as_str).and_then(photocraft_io::GradientMethod::from_name);
    let stops = match method {
        Some(m) if stops.len() >= 2 => {
            let smoothness = (f(p, "smoothness", 100.0) / 100.0).clamp(0.0, 1.0);
            // Smooth at 100 % Smoothness bakes the colour and opacity stops apart: the colours by
            // the method, the opacity by Smooth's measured transparency curve (#12010). Merged
            // stops would take the nearest stop's alpha. Other Smoothness values keep that path;
            // the other methods use straight opacity between the merged stops until measured.
            let split = if m == photocraft_io::GradientMethod::Smooth && smoothness >= 1.0 { split_stops(s, p, fg)? } else { None };
            match split {
                Some(split)
                    if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask
                        && s.active().is_some_and(|st| {
                            use photocraft_color::{ColorMode, SampleType};
                            matches!(st.doc.mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab)
                                && matches!(st.doc.depth, SampleType::U8 | SampleType::U16)
                        }) =>
                {
                    smooth_split_stops_with(split, photocraft_io::gradient_bake::bake_smooth_mask_opacity)
                }
                Some(split) => smooth_split_stops(split),
                None => {
                    let colors = stops.iter().map(|(t, c)| (*t, photocraft_color::Color::rgba(c[0], c[1], c[2], c[3]))).collect();
                    let mids = vec![0.5; stops.len() - 1];
                    let baked = if m == photocraft_io::GradientMethod::Smooth {
                        photocraft_io::bake_gradient(colors, &mids, smoothness, m)
                    } else {
                        photocraft_io::gradient_bake::bake_with_linear_alpha(colors, &mids, smoothness, m)
                    };
                    baked
                        .into_iter()
                        .map(|(t, c)| {
                            let rgb = c.to_rgb();
                            (t, [rgb[0], rgb[1], rgb[2], c.alpha])
                        })
                        .collect()
                }
            }
        }
        _ => stops,
    };
    let reverse = b(p, "reverse", false);
    let opacity = opacity(p, "paint.gradient")?;
    let mode = fill_mode(p, "paint.gradient", false)?;
    let target = crate::channel_cmds::target_of(p);
    // Masks and channels have no transparency to paint behind: Behind would change nothing there.
    if mode == FillMode::Behind && target != crate::channel_cmds::Target::Pixels {
        return Err(EngineError::BadParams { cmd: "paint.gradient".into(), msg: "mode `behind` paints only a layer's pixels, not a mask or channel".into() });
    }
    let dither = b(p, "dither", true); // Photoshop dithers gradients by default (reduces banding).
    let layer = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|st| st.active_layer) };
    s.edit(step_name(p), |doc, _| {
        // The measured 50% setting uses 8-bit source coverage for these layer masks and Classic pixel gradients.
        let opacity = if p.get("opacity").and_then(Value::as_f64) == Some(50.0)
            && match target {
                crate::channel_cmds::Target::Mask => {
                    matches!((doc.mode, doc.depth), (ColorMode::Rgb | ColorMode::Grayscale, _) | (ColorMode::Cmyk | ColorMode::Lab, SampleType::U8))
                }
                crate::channel_cmds::Target::Pixels => {
                    (method_param.is_none() || method == Some(photocraft_io::GradientMethod::Classic))
                        && matches!((doc.mode, doc.depth), (ColorMode::Rgb, SampleType::U16 | SampleType::F32) | (ColorMode::Cmyk, SampleType::U16))
                }
                _ => false,
            } {
            128.0 / 255.0
        } else {
            opacity
        };
        let sel = doc.selection.clone();
        let area = sel.as_ref().map(|m| m.content_bounds()).filter(|r| !r.is_empty()).unwrap_or_else(|| doc.bounds()).intersect(&doc.bounds());
        // The RGB 8- and 16-bit layer mask uses Normal for modes that need a colour backdrop.
        let mode = if matches!(mode, FillMode::Blend(blend) if !blend.is_separable())
            && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask
            && doc.mode == photocraft_color::ColorMode::Rgb
            && matches!(doc.depth, photocraft_color::SampleType::U8 | photocraft_color::SampleType::U16)
        {
            FillMode::Blend(photocraft_color::BlendMode::Normal)
        } else {
            mode
        };
        let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
        paint_gradient(surf, area, from, to, shape, &stops, reverse, opacity, mode, dither, sel.as_ref(), lock);
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The History step `p` makes: a drag into a layer mask names the mask (#17519); every other
/// target keeps the command's own name.
pub(crate) fn step_name(p: &Value) -> &'static str {
    match crate::channel_cmds::target_of(p) {
        crate::channel_cmds::Target::Mask => GRADIENT_MASK_STEP,
        _ => GRADIENT_STEP,
    }
}

/// The Gradient tool's step on a layer's own pixels.
pub(crate) const GRADIENT_STEP: &str = "Gradient";
/// The Gradient tool's step on a layer mask (#17519).
pub(crate) const GRADIENT_MASK_STEP: &str = "Draw gradient on mask";

/// Smooth's colour and opacity stops baked apart, then joined. Both bakes sample the same
/// positions, so the alpha is multiplied in at each one: [`gradients::apply_opacity`] would cut
/// every interval into four (385 stops instead of 97), and `paint_gradient` scans the stops for
/// every pixel. Positions that differ still go through `apply_opacity`.
pub(crate) fn smooth_split_stops(stops: gradients::FillStops) -> gradients::Stops {
    smooth_split_stops_with(stops, photocraft_io::bake_gradient_smooth_opacity)
}

fn smooth_split_stops_with((cs, os): gradients::FillStops, bake_opacity: impl FnOnce(Vec<(f32, f32)>, &[f32]) -> Vec<(f32, f32)>) -> gradients::Stops {
    let mids = vec![0.5; cs.len().saturating_sub(1)];
    let colours: gradients::Stops = photocraft_io::bake_gradient(cs, &mids, 1.0, photocraft_io::GradientMethod::Smooth)
        .into_iter()
        .map(|(t, c)| {
            let rgb = c.to_rgb();
            (t, [rgb[0], rgb[1], rgb[2], 1.0])
        })
        .collect();
    let omids = vec![0.5; os.len().saturating_sub(1)];
    let opacity = bake_opacity(os, &omids);
    if colours.len() != opacity.len() || colours.iter().zip(&opacity).any(|(c, o)| (c.0 - o.0).abs() > 1e-6) {
        return gradients::apply_opacity(colours, &opacity);
    }
    colours
        .into_iter()
        .zip(opacity)
        .map(|((t, mut c), (_, a))| {
            c[3] = if a.is_finite() { a.clamp(0.0, 1.0) } else { 1.0 };
            (t, c)
        })
        .collect()
}

/// The Gradient tool's colour stops (opaque) and opacity stops kept apart, for Smooth's own
/// transparency curve. `None` when the opacity is constant, or when legacy `colors` carry their
/// own alpha (that case keeps the merged stops). A single colour stop spans the whole gradient.
fn split_stops(s: &Session, p: &Value, fg: [f32; 4]) -> Result<Option<gradients::FillStops>> {
    let (mut cs, os) = match gradients::tool_fill_stops(s, p)? {
        Some(split) => split,
        None => {
            // The legacy `colors` list, evenly spaced.
            let colors: Vec<[f32; 4]> = p.get("colors").and_then(Value::as_array).map(|a| a.iter().map(|v| color(Some(v), fg)).collect()).unwrap_or_default();
            if colors.iter().any(|c| c[3] < 1.0) {
                return Ok(None);
            }
            let n = colors.len();
            let cs = colors
                .iter()
                .enumerate()
                .map(|(i, c)| (if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 }, photocraft_color::Color::rgb(c[0], c[1], c[2])))
                .collect();
            (cs, gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default())
        }
    };
    if os.iter().all(|o| (o.1 - 1.0).abs() < 1e-6) {
        return Ok(None);
    }
    if let [(_, c)] = cs.as_slice() {
        cs = vec![(0.0, *c), (1.0, *c)];
    }
    Ok(if cs.is_empty() { None } else { Some((cs, os)) })
}

/// Paint helper command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "paint.bucket",
            label: "Paint Bucket",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"tolerance":0..255=32,"contiguous":bool=true,"antiAlias":bool=true,"sampleAllLayers":bool=false,"contents":"foreground|pattern"="foreground","color":"#rrggbb"=foreground,"pattern":id|name (contents=pattern),"scale":%=100,"angle":deg,"opacity":1..100=100,"mode":"normal|multiply|…|behind (fills only transparency)|clear (erases the filled area)"="normal","target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target}"##,
            enabled: crate::cmd::has_paintable,
            run: bucket,
            journal: true,
        },
        CommandSpec {
            id: "paint.outlineFill",
            label: "Outline Fill",
            menu: &[],
            shortcut: None,
            params: r##"{"points":[[x,y],…] (document px, at least 3; the outline closes back to the first),"erase":bool=false (clears the enclosed area),"antiAlias":bool=true,"color":"#rrggbb"=foreground,"opacity":1..100=100,"mode":"normal|multiply|…|behind (fills only transparency)|clear (erases the enclosed area)"="normal","source":"foreground"|"average" (the mean colour inside the outline)="foreground","sampleLayer":"current"|"all"|…="current" (what Average reads),"style":"fill"|"stroke"|"fillStroke"="fill","strokeWidth":1..250=3,"strokeLocation":"inside"|"center"|"outside"="center","strokeColor":"#rrggbb"=the fill colour (Stroke) or background (Fill & Stroke),"feather":0..250 px=0,"newLayer":bool=false (paints a new layer above, made active; not with clear),"layer":id?,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target}"##,
            enabled: crate::cmd::has_paintable,
            run: outline_fill,
            journal: true,
        },
        CommandSpec {
            id: "paint.gradient",
            label: "Gradient",
            menu: &[],
            shortcut: None,
            params: r##"{"from":[x,y],"to":[x,y],"style":"linear|radial|angle|reflected|diamond"="linear","colors":["#rrggbb",…]? (evenly spaced),"gradient":preset name?,"stops":[[t,"#rrggbb"|"foreground"|"background"],…]?,"transparency":[[t,0..100],…]? (default: the current gradient, see gradient.presets.select),"method":"classic|perceptual|linear|smooth"? (Photoshop's interpolation; omitted: straight stops),"smoothness":0..100=100,"reverse":bool=false,"dither":bool=true,"opacity":1..100=100,"mode":"normal|multiply|…|behind (paints only transparency)"="normal","layer":id? (default: the active layer; a layer name also works),"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target,"classic":bool? (the Gradient tool's mode: false = Gradient mode, whose refusals on a hidden or Lock All layer's mask use that mode's texts; true or omitted = the generic refusals)}"##,
            enabled: crate::cmd::has_paintable,
            run: gradient,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "gradient_mask_greyed_modes_tests.rs"]
mod gradient_mask_greyed_modes_tests;

#[cfg(test)]
mod bucket_no_op_history_tests;

#[cfg(test)]
mod bucket_bitmap_tests;

#[cfg(test)]
#[path = "gradient_mask_smooth_transparency_tests.rs"]
mod gradient_mask_smooth_transparency_tests;

#[cfg(test)]
mod bucket_behind_tests;

#[cfg(test)]
mod outline_fill_tests;

#[cfg(test)]
#[path = "gradient_opacity_step_tests.rs"]
mod gradient_opacity_step_tests;
