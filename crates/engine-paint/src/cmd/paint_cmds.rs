//! Paint helpers: Paint Bucket, Outline Fill and Gradient tool.

mod deep_mask_ramp;

use photocraft_algo::paint::{
    BucketMatch, FillMode, GradientDither, GradientShape, bucket_fill_found, bucket_fill_inks, bucket_fill_region_inks, bucket_find, in_linear_light,
    paint_gradient_inks, sample_stops, smooth_black_to_white_in_linear_light,
};
use photocraft_algo::selection::Region;
use photocraft_color::{ColorMode, SampleType};
use photocraft_geom::{Rect, TILE_SIZE};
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

/// Bake either order of the two opaque endpoints with the same black → white ramp (#17541).
/// Smooth's measured table runs in one direction, so reverse the sampling for white → black.
fn normalize_black_to_white(stops: &mut [(f32, [f32; 4])], reverse: &mut bool) -> bool {
    let [(t0, c0), (t1, c1)] = stops else { return false };
    let half_code = 0.5 / 255.0;
    if !(t0.abs() <= half_code && (*t1 - 1.0).abs() <= half_code) {
        return false;
    }
    let grey = |c: [f32; 4], v: f32| c[3] > 1.0 - half_code && [c[0], c[1], c[2]].iter().all(|x| (x - v).abs() <= half_code);
    if grey(*c0, 1.0) && grey(*c1, 0.0) {
        std::mem::swap(c0, c1);
        *reverse = !*reverse;
        return true;
    }
    grey(*c0, 0.0) && grey(*c1, 1.0)
}

/// `opacity` (1..100 %) as a coverage in 0.01..=1, clamped like the Magic Eraser's: a value
/// above 1 would overshoot the blend (#4167).
fn opacity(p: &Value, cmd: &str) -> Result<f32> {
    Ok(crate::eraser_cmds::number(p, cmd, "opacity", 100.0, 1.0..=100.0)? as f32 / 100.0)
}

/// The `mode` of `cmd`: a blend mode (not Pass Through, a group's), `behind`, or `clear` where
/// `clear` is true (the Paint Bucket's, and the gradient's for scripts: the Classic gradient's
/// Mode list has no Clear, #12011, #17532).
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

/// The colour-table entry a colour fill of `p`'s target writes in an Indexed Color document: the
/// nearest opaque entry to `c`, at full alpha. `None` outside Indexed Color, and for masks and
/// channels, which are gray.
fn indexed_fill_color(doc: &photocraft_doc::Document, p: &Value, c: [f32; 4]) -> Option<[f32; 4]> {
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let table = doc.color_table.as_ref().filter(|_| pixels && doc.mode == photocraft_color::ColorMode::Indexed)?;
    let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = table.rgb(table.nearest_opaque([level(c[0]), level(c[1]), level(c[2])])?);
    Some([r, g, b, 1.0])
}

/// Refuses a click the document's colour mode can't take, before it settles a floating selection
/// (#26993): any in Bitmap, and Clear on the pixels in Indexed Color.
pub(crate) fn bucket_mode_refusal(s: &Session, p: &Value) -> Result<()> {
    let clears_pixels =
        || crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && matches!(fill_mode(p, "paint.bucket", true), Ok(FillMode::Clear));
    match s.active().map(|st| st.doc.mode) {
        Some(ColorMode::Bitmap) => Err(EngineError::Other(BITMAP_REFUSAL.into())),
        Some(ColorMode::Indexed) if clears_pixels() => {
            Err(EngineError::Other("Paint Bucket Clear is unavailable in Indexed Color. Convert the image to RGB Color to clear pixels.".into()))
        }
        _ => Ok(()),
    }
}

fn bucket(s: &mut Session, p: &Value) -> Result<Value> {
    let fg = s.tools.foreground;
    let c = color(p.get("color"), fg);
    let (x, y) = (f(p, "x", 0.0).floor() as i32, f(p, "y", 0.0).floor() as i32);
    let (tol, contiguous, aa) = (f(p, "tolerance", 32.0), b(p, "contiguous", true), b(p, "antiAlias", true));
    let opacity = opacity(p, "paint.bucket")?;
    let mode = fill_mode(p, "paint.bucket", true)?;
    bucket_mode_refusal(s, p)?;
    let all = b(p, "sampleAllLayers", false) && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    // Fill source: foreground colour (default) or a pattern (the Paint Bucket "Fill" dropdown).
    let source = p.get("contents").or_else(|| p.get("source")).and_then(Value::as_str).unwrap_or("foreground");
    // An Indexed Color fill writes one colour-table entry over the whole region, so it never adds
    // a colour outside the table, and Anti-alias has no effect (#17746). Patterns keep their
    // existing path. The unmeasured fractional interval between 49 and 50 percent does too
    // (#17747); whole-percent Indexed fills use Threshold, except for Dissolve's canvas map.
    let indexed = s
        .active()
        .filter(|_| source != "pattern" && (opacity <= 0.49 || opacity >= 0.5))
        .and_then(|d| indexed_fill_color(&d.doc, p, c).map(|entry| (entry, d.doc.color_table.clone())));
    // One grey on an ink or spot channel, as Edit › Fill paints it (#28466).
    let c = crate::channel_cmds::ink_grey(s, p, c).unwrap_or(c);
    let (c, aa, table) = match indexed {
        Some((entry, table)) => (entry, false, table),
        None => (c, aa, None),
    };
    let dissolve = table.is_some() && mode == FillMode::Blend(photocraft_color::BlendMode::Dissolve);
    let strength = opacity;
    let (opacity, mode) = if table.is_some() {
        (if dissolve || opacity >= 0.5 { 1.0 } else { 0.0 }, FillMode::Blend(photocraft_color::BlendMode::Normal))
    } else {
        (opacity, mode)
    };
    // Reuse the fixed Gradient/Edit Fill map without changing generic bucket compositing.
    // A skipped texel has zero source alpha; selection coverage and palette snapping retain
    // their existing order, and the region still produces one edit at subthreshold opacity.
    let foreground = |x, y| {
        let mut color = c;
        if dissolve && !photocraft_color::dissolve_paints(x, y, strength) {
            color[3] = 0.0;
        }
        color
    };
    // Other visible layers can define the region, but the fill still writes only to the target.
    let region = if all {
        // All Layers matches the composite as a single-layer fill matches its own pixels (#17734),
        // measured for RGB/8 with Anti-alias off into a layer whose transparency is not locked.
        // RGB/16 takes its single-layer rule too, which reads a candidate's stored alpha where the
        // seed's is an exact 8-bit step, so its composite is sampled with those alphas. Anti-alias
        // on, a transparency-locked target, and the other modes and depths keep
        // `wand_region`'s per-channel rule.
        let rgb = |depth| s.active().is_some_and(|d| d.doc.mode == ColorMode::Rgb && d.doc.depth == depth);
        // A `layer` that does not resolve reads as unlocked here and fails the command where it did.
        let locked = crate::commands::layer_param(s, p).is_ok_and(|id| s.active().is_some_and(|d| d.doc.effective_locks(id).transparency));
        if !aa && !locked && rgb(SampleType::U8) {
            let (area, img) = crate::selection_cmds::sample_rgba8(s, true)?;
            let region = photocraft_algo::selection::bucket_region_rgba8(&img, None, area, (x, y), tol, contiguous, aa);
            drop(img);
            region
        } else if !aa && !locked && rgb(SampleType::U16) {
            let d = s.active().ok_or(EngineError::NoDocument)?;
            let area = d.doc.bounds();
            let mut stored = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Rgb, SampleType::U16, true));
            // `stored` takes 8 bytes a pixel more.
            let img = crate::selection_cmds::composite_rgba8(&d.doc, 8, |band| {
                stored
                    .try_write_region(band.rect, band.px.as_flattened())
                    .map_err(|e| crate::allocation::error(crate::selection_cmds::REGION_PURPOSE, &e.to_string()))
            })?;
            photocraft_algo::selection::bucket_region_rgba8(&img, Some(&stored), area, (x, y), tol, contiguous, aa)
        } else {
            let (area, img) = crate::selection_cmds::sample_rgba8(s, true)?;
            let region = photocraft_algo::selection::wand_region(&img, area, (x, y), tol, contiguous, aa);
            drop(img);
            region
        }
    } else {
        None
    };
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
    // A pattern is rendered over the whole canvas as floats beside the region's buffers; with All Layers
    // the search is over, and its mask is already in memory: nothing of its 6 bytes a pixel is still to come.
    if let Some(d) = s.active().filter(|_| !all || (pattern.is_some() && region.is_some())) {
        crate::selection_cmds::check_region_memory(
            d.doc.bounds(),
            match (pattern.is_some(), all) {
                (true, true) => 10,
                (true, false) => 16,
                (false, _) => 0,
            },
        )?;
    }
    let doc_mode = s.active().map(|d| d.doc.mode);
    let filled = photocraft_algo::paint::in_document_mode(doc_mode, || {
        s.edit("Paint Bucket", |doc, _| {
            let area = doc.bounds();
            let sel = doc.selection.clone();
            let ink = crate::channel_cmds::is_spot_target(doc, p);
            let (stored, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
            // An ink channel stores ink: the fill goes over its tone (#28466). The flood is found on the tone read tile by tile,
            // and only the tiles under the region are turned over to paint on, so a small fill costs what it covers.
            let mut reach = area;
            let mut found = None;
            if ink {
                if let Some(r) = &region {
                    reach = r.bbox.intersect(&area);
                } else if !all {
                    let img = crate::channel_cmds::tone_rgba8(stored, area)?;
                    let f = bucket_find(stored, &img, area, (x, y), BucketMatch { tolerance: tol, contiguous, anti_alias: aa }, lock);
                    reach = f.as_ref().map_or(photocraft_geom::Rect::EMPTY, |f| f.region.bbox.intersect(&area));
                    found = Some(f);
                } else {
                    reach = photocraft_geom::Rect::EMPTY;
                }
            }
            let mut tone = ink.then(|| crate::channel_cmds::InkTone::within(stored, reach)).transpose()?;
            let surf = tone.as_mut().map_or(&mut *stored, |t| &mut t.painted);
            let pre = table.as_ref().map(|_| surf.clone());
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
                    match &found {
                        Some(f) => f.as_ref().is_some_and(|f| {
                            bucket_fill_found(surf, f, opacity, sel.as_ref(), src, None, mode);
                            true
                        }),
                        None => bucket_fill_inks(surf, area, (x, y), tol, contiguous, aa, opacity, sel.as_ref(), lock, src, None, mode),
                    }
                }
            } else if let Some(region) = &region {
                bucket_fill_region_inks(surf, region, opacity, sel.as_ref(), lock, foreground, inks, mode);
                true
            } else {
                match &found {
                    Some(f) => f.as_ref().is_some_and(|f| {
                        bucket_fill_found(surf, f, opacity, sel.as_ref(), foreground, inks, mode);
                        true
                    }),
                    None => bucket_fill_inks(surf, area, (x, y), tol, contiguous, aa, opacity, sel.as_ref(), lock, foreground, inks, mode),
                }
            };
            if let (Some(t), Some(pre)) = (&table, &pre) {
                crate::brush_cmds::keep_in_color_table(t, pre, surf, reach);
            }
            surf.prune();
            if let Some(tone) = tone {
                tone.store(stored, reach)?;
            }
            Ok(ok)
        })
    })?;
    Ok(json!({ "filled": filled }))
}

/// The points form takes no `historyName`: only the `path` form names its step. Checked as the command is admitted too,
/// so a refused request leaves a floating selection floating.
pub(crate) fn points_history_name_refusal(p: &Value) -> Result<()> {
    if p.get("historyName").is_some_and(|v| !v.is_null()) {
        return Err(EngineError::BadParams { cmd: "paint.outlineFill".into(), msg: "`historyName` goes only with `path`".into() });
    }
    Ok(())
}

/// Outline Fill (#13506): fills the polygon `points` (document pixels, by winding, as the Lasso
/// selects it) with the foreground colour on the target, as one history step, without making
/// or changing a selection. The active selection still clips the fill, as it clips the Paint
/// Bucket's. `erase` clears the enclosed area instead. `source: "average"` fills with the average
/// colour of what `sampleLayer` shows inside the outline (default: the layer being filled).
/// `style` strokes the outline (`strokeWidth`, `strokeLocation`, as Edit › Stroke) instead of or
/// after filling it (along the edge of the area it fills), `feather` softens both, and `newLayer` paints on a new layer above the
/// target, which becomes active, in the same history step.
fn outline_fill(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "paint.outlineFill";
    if p.get("path").is_some_and(|v| !v.is_null()) {
        return path_shape_fill(s, p);
    }
    points_history_name_refusal(p)?;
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
    let which =
        if p.get("sampleLayer").is_none_or(Value::is_null) { crate::sample_cmds::SampleLayers::Current } else { crate::sample_cmds::layers_param(CMD, p)? };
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
    outline_fill_mode_refusal(s, p)?;
    // A foreground picked as CMYK fills a CMYK document with the picked inks, as the bucket does.
    let inks =
        if p.get("color").is_none_or(Value::is_null) { s.tools.picked_role_cmyk(0) } else { s.tools.matching_cmyk([c[0], c[1], c[2]]) }.filter(|_| c[3] >= 1.0);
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
    // The polygon's edge work is bounded before anything is rasterized, as the Lasso's is: a bounded
    // canvas window does not bound the edges walked over its rows.
    let sub = if anti_alias { 4 } else { 1 };
    if photocraft_algo::selection::polygon_edge_samples(&pts, doc.bounds(), sub) > photocraft_algo::selection::MAX_EDGE_SAMPLES {
        return Err(bad("the outline has too many edges over too many rows to rasterize"));
    }
    let expanded = stroke || feather > 0.0;
    let sample_average = average && fill && mode != FillMode::Clear;
    let dissolve = mode == FillMode::Blend(photocraft_color::BlendMode::Dissolve);
    // The masks are dense over the outline's window, which a sparse document does not bound: the
    // working memory is checked before any of it is allocated.
    let band = stroke.then(|| stroke_bands(width, location));
    let window = outline_window(&pts, doc.bounds(), band.unwrap_or((0, 0)), feather);
    let bytes_per_px = outline_bytes_per_px(fill, band.is_some(), feather > 0.0, sample_average && (expanded || dissolve), dissolve, sample_average);
    crate::allocation::check_dense(window, bytes_per_px, "Outline Fill")?;
    // Expanded masks already rasterize the polygon. Average also needs its unfeathered interior, and
    // Dissolve's resolved masks must not change its weights; without either, the fill region doubles as that interior.
    let inside = if sample_average && (expanded || dissolve) { outline_region(&pts, doc.bounds(), anti_alias) } else { None };
    let (fill_region, stroke_region) = if expanded {
        outline_masks(&pts, doc.bounds(), anti_alias, fill, stroke.then_some((width, location)), feather)
    } else {
        (outline_region(&pts, doc.bounds(), anti_alias), None)
    };
    let clip = |r: Option<Region>| r.filter(|r| doc.selection.as_ref().is_none_or(|m| overlaps(r, m)));
    let (fill_region, stroke_region) = (clip(fill_region), clip(stroke_region));
    // Dissolve (#17526) paints each pixel whole or not at all. The decision is taken on the outline's coverage
    // with the selection and opacity, and the pixels it accepts paint at full strength.
    let (fill_region, stroke_region, paint_opacity, paint_sel) = if dissolve {
        let resolve = |r: Option<Region>| r.and_then(|r| dissolve_region(&r, opacity, doc.selection.as_ref()));
        (resolve(fill_region), resolve(stroke_region), 1.0, None)
    } else {
        (fill_region, stroke_region, opacity, doc.selection.clone())
    };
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
    // Average colours the fill only: a stroke alone keeps the foreground colour, and an empty interior is no reason to refuse it.
    let (c, inks) = if sample_average {
        // Each pixel counts as much as the outline covers it (unfeathered), clipped by the selection.
        let sel = doc.selection.as_ref();
        let sample = if expanded || dissolve { inside.as_ref() } else { fill_region.as_ref() };
        let avg = sample
            .and_then(|r| crate::sample_cmds::average_over(doc, layer, which, r.bbox, |x, y| r.at(x, y) * sel.map_or(1.0, |m| m.sample_channel(x, y, 0))))
            .ok_or_else(|| EngineError::Other(OUTLINE_AVERAGE_EMPTY.into()))?;
        ([avg[0], avg[1], avg[2], 1.0], None)
    } else {
        (c, inks)
    };
    let (sc, stroke_inks) = stroke_paint.unwrap_or((c, inks));
    let grey = |c| if new_layer { c } else { crate::channel_cmds::ink_grey(s, p, c).unwrap_or(c) };
    let (c, sc) = (grey(c), grey(sc));
    // Behind skips every pixel that is already opaque (and every pixel when transparency is locked). A region
    // paints only with its own paint's alpha, so a transparent fill leaves an opaque stroke eligible. An outline
    // that can only skip pixels must not count as an Undo step.
    if mode == FillMode::Behind && !new_layer {
        doc.scratch_health().map_err(EngineError::Other)?;
        let generation = photocraft_raster::spill::read_error_generation();
        let mut probe = (**doc).clone();
        let (surface, lock) = crate::channel_cmds::target_surface(&mut probe, layer, p)?;
        let fmt = surface.format();
        let paints = |region: Option<&Region>, alpha: f32| {
            alpha > 0.0
                && region.is_some_and(|region| {
                    any_outline_pixel(region, |x, y| {
                        doc.selection.as_ref().is_none_or(|mask| mask.sample_channel(x, y, 0) > 0.0)
                            && surface.sample_channel(x, y, fmt.mode.color_channels()) < 1.0
                    })
                })
        };
        let can_paint = !lock && fmt.alpha && (paints(fill_region.as_ref(), c[3]) || paints(stroke_region.as_ref(), sc[3]));
        photocraft_raster::spill::check_since(generation).map_err(EngineError::Other)?;
        if !can_paint {
            return Ok(json!({ "filled": false }));
        }
    }
    let pixels = Value::Null;
    let doc_mode = Some(doc.mode);
    let made = photocraft_algo::paint::in_document_mode(doc_mode, || {
        s.edit("Outline Fill", |doc, active| {
            let (target, tp) = if new_layer {
                let l = photocraft_doc::Layer::raster(doc.next_layer_name("Layer"), doc.pixel_format());
                let id = crate::layer_place::insert_new(doc, layer, l, crate::layer_place::Place::Auto);
                *active = Some(id);
                (Some(id), &pixels)
            } else {
                (layer, p)
            };
            let area = doc.bounds();
            let ink = crate::channel_cmds::is_spot_target(doc, tp);
            let (stored, lock) = crate::channel_cmds::target_surface(doc, target, tp)?;
            // Over the tone of an ink channel, as the Paint Bucket (#28466). The regions paint inside their boxes only, so
            // only the tiles under them are turned over.
            let reach = fill_region.iter().chain(&stroke_region).fold(Rect::EMPTY, |r, region| r.union(&region.bbox)).intersect(&area);
            let mut tone = ink.then(|| crate::channel_cmds::InkTone::within(stored, reach)).transpose()?;
            let surf = tone.as_mut().map_or(&mut *stored, |t| &mut t.painted);
            if let Some(r) = &fill_region {
                bucket_fill_region_inks(surf, r, paint_opacity, paint_sel.as_ref(), lock, |_, _| c, inks, mode);
            }
            if let Some(r) = &stroke_region {
                bucket_fill_region_inks(surf, r, paint_opacity, paint_sel.as_ref(), lock, |_, _| sc, stroke_inks, mode);
            }
            surf.prune();
            if let Some(tone) = tone {
                tone.store(stored, reach)?;
            }
            Ok(target.filter(|_| new_layer))
        })
    })?;
    Ok(match made {
        Some(id) => json!({ "filled": true, "layer": id.0 }),
        None => json!({ "filled": true }),
    })
}

/// The History steps a shape tool's drag into a mask or channel takes, one per tool.
const SHAPE_TOOL_STEPS: [&str; 7] = ["Rectangle Tool", "Ellipse Tool", "Triangle Tool", "Polygon Tool", "Star Tool", "Line Tool", "Custom Shape Tool"];

/// The `path` form of `paint.outlineFill`, what a shape tool draws with while the Quick Mask or an alpha channel is
/// edited (#33437): fills the area of a vector path, its holes left out, on the target as one History step named
/// `historyName`. The selection clips the fill. On a mask or channel the colour paints as the grey the Pencil gives it.
fn path_shape_fill(s: &mut Session, p: &Value) -> Result<Value> {
    let PathShape { step, shape, window, layer } = path_shape_plan(s, p)?;
    // The plan checked the colour is finite.
    let c = color(p.get("color"), s.tools.foreground);
    // A mask or channel holds the colour's grey, so inks matter on a layer's pixels only.
    let on_pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let inks = if p.get("color").is_none_or(Value::is_null) { s.tools.picked_role_cmyk(0) } else { s.tools.matching_cmyk([c[0], c[1], c[2]]) };
    let inks = inks.filter(|_| on_pixels && c[3] >= 1.0);
    let c = crate::brush_cmds::pencil_gray_on_target(s, p).map_or(c, |gray| gray.apply(c));
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let hard = !b(p, "antiAlias", true);
    let level = |v: f32| if hard { if v >= 0.5 { 255 } else { 0 } } else { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
    let mask: Vec<u8> = if window.is_empty() { Vec::new() } else { shape.render(window).into_iter().map(level).collect() };
    let region = Region { bbox: window, mask };
    let selection = doc.selection.clone();
    // As for a drawn outline: covering no canvas pixel, or none the selection takes in, adds no History step.
    if c[3] <= 0.0 || region.mask.iter().all(|&v| v == 0) || selection.as_ref().is_some_and(|m| !overlaps(&region, m)) {
        crate::channel_cmds::target_surface(&mut (**doc).clone(), layer, p)?;
        return Ok(json!({ "filled": false }));
    }
    let doc_mode = Some(doc.mode);
    photocraft_algo::paint::in_document_mode(doc_mode, || {
        s.edit(step, |doc, _| {
            let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
            let mode = FillMode::Blend(photocraft_color::BlendMode::Normal);
            bucket_fill_region_inks(surf, &region, 1.0, selection.as_ref(), lock, |_, _| c, inks, mode);
            surf.prune();
            Ok(())
        })
    })?;
    Ok(json!({ "filled": true }))
}

/// What the `path` form of `paint.outlineFill` fills: the History step, the path's rasterizer, the window it covers
/// on the canvas and the layer it works on.
struct PathShape {
    step: &'static str,
    shape: photocraft_vector::Rasterizer,
    window: Rect,
    layer: Option<photocraft_doc::LayerId>,
}

/// Everything the `path` form refuses without painting, in the order the fill reaches it, short of rendering. The
/// dispatcher runs it as the command is admitted ([`path_shape_refusal`]) so a refused fill leaves a floating selection
/// floating, and the fill runs it again before it paints.
fn path_shape_plan(s: &Session, p: &Value) -> Result<PathShape> {
    const CMD: &str = "paint.outlineFill";
    // `coalesce` is every command's: the dispatcher reads it.
    const TAKES: [&str; 7] = ["path", "antiAlias", "color", "historyName", "layer", "target", "coalesce"];
    let bad = |msg: String| EngineError::BadParams { cmd: CMD.into(), msg };
    let set = |(k, v): (&String, &Value)| (!v.is_null() && !k.starts_with("__") && !TAKES.contains(&k.as_str())).then(|| k.clone());
    if let Some(key) = p.as_object().and_then(|o| o.iter().find_map(set)) {
        return Err(bad(format!("`{key}` does not go with `path`")));
    }
    let step = match p.get("historyName") {
        None | Some(Value::Null) => "Outline Fill",
        Some(v) => SHAPE_TOOL_STEPS
            .into_iter()
            .find(|name| v.as_str() == Some(name))
            .ok_or_else(|| bad(format!("`historyName` must be one of \"{}\"", SHAPE_TOOL_STEPS.join("\", \""))))?,
    };
    let path = crate::vector_cmds::parse_path(p.get("path").unwrap_or(&Value::Null)).map_err(&bad)?;
    photocraft_vector::flatten::validate_shape(&path, None).map_err(|e| bad(e.into()))?;
    outline_fill_mode_refusal(s, p)?;
    if color(p.get("color"), s.tools.foreground).iter().any(|v| !v.is_finite()) {
        return Err(bad("`color` must be finite".into()));
    }
    let layer =
        if p.get("layer").is_some_and(|v| !v.is_null()) { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|st| st.active_layer) };
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    // The target must exist before a floating selection drops, as `target_surface` will find it when the fill paints.
    match crate::channel_cmds::target_of(p) {
        crate::channel_cmds::Target::Alpha(i) if i >= doc.channels.len() => {
            return Err(EngineError::Other(format!("no alpha channel {i} (document has {})", doc.channels.len())));
        }
        crate::channel_cmds::Target::QuickMask if doc.quick_mask.is_none() => return Err(EngineError::Other("not in Quick Mask mode".into())),
        crate::channel_cmds::Target::Alpha(_) | crate::channel_cmds::Target::QuickMask => {}
        _ => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            // What `paint_surface` refuses for the layer, in its order, without mutating the document.
            if crate::commands::is_mask_target(p) {
                crate::commands::check_all_unlocked(doc, id)?;
            } else {
                crate::commands::check_pixels_unlocked(doc, id)?;
            }
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            match crate::channel_cmds::target_of(p) {
                crate::channel_cmds::Target::FilterMask => photocraft_engine_core::smart_cmds::filter_mask_paintable(l).map_err(EngineError::Other)?,
                crate::channel_cmds::Target::Mask if l.mask.is_none() => return Err(EngineError::Other("layer has no mask".into())),
                crate::channel_cmds::Target::Mask => {}
                _ if l.generative.is_some() => return Err(EngineError::Other(photocraft_engine_core::generative_cmds::PAINT_REFUSAL.into())),
                _ if l.surface().is_none() => return Err(EngineError::Other("not a pixel layer".into())),
                _ => {}
            }
        }
    }
    let shape = photocraft_vector::fill_rasterizer(&path, photocraft_vector::DEFAULT_TOLERANCE);
    // An inverted path has no bounds of its own: it covers the canvas around its outline.
    let canvas = doc.bounds();
    let window = if shape.is_inverted() { canvas } else { shape.pixel_bounds().unwrap_or(Rect::EMPTY).intersect(&canvas) };
    // The float coverage and the mask made of it.
    crate::allocation::check_dense(window, 5, step)?;
    Ok(PathShape { step, shape, window, layer })
}

/// [`path_shape_plan`] for the `path` form of `paint.outlineFill`, as the command is admitted, before a floating
/// selection drops. Only for params that have a `path`.
pub(crate) fn path_shape_refusal(s: &Session, p: &Value) -> Result<()> {
    path_shape_plan(s, p).map(drop)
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
fn outline_masks(
    pts: &[(f32, f32)],
    canvas: Rect,
    anti_alias: bool,
    fill: bool,
    stroke: Option<(usize, StrokeAt)>,
    feather: f32,
) -> (Option<Region>, Option<Region>) {
    use photocraft_algo::selection as sel;
    let (out_px, in_px) = stroke.map_or((0, 0), |(w, at)| stroke_bands(w, at));
    let window = outline_window(pts, canvas, (out_px, in_px), feather);
    let area = window.intersect(&canvas);
    if area.is_empty() {
        return (None, None);
    }
    let (w, h) = (window.width() as usize, window.height() as usize);
    let cov = sel::lasso_window(pts, window, window, anti_alias);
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
        outer.iter_mut().zip(inner).for_each(|(o, i)| *o = (*o - i).clamp(0.0, 1.0));
        outer
    });
    let filled = if fill { crop(soften(cov)) } else { None };
    (filled, band.and_then(|b| crop(soften(b))))
}

/// The pixels a stroke of `width` at `at` reaches outside and inside the outline, in whole-pixel
/// bands: Center puts the odd pixel inside, as Edit › Stroke does.
fn stroke_bands(width: usize, at: StrokeAt) -> (usize, usize) {
    match at {
        StrokeAt::Inside => (0, width),
        StrokeAt::Outside => (width, 0),
        StrokeAt::Center => (width / 2, width.div_ceil(2)),
    }
}

/// The window [`outline_masks`] works on: the outline's bounding box grown by the stroke's `bands`
/// and the feather's reach, within the canvas grown the same way. It holds every window the command
/// rasterizes or samples, so it sizes the working-memory check.
fn outline_window(pts: &[(f32, f32)], canvas: Rect, bands: (usize, usize), feather: f32) -> Rect {
    let margin = i32::try_from(bands.0.max(bands.1) + photocraft_algo::selection::feather_reach(feather) + 2).unwrap_or(i32::MAX / 4);
    let grow = |r: Rect| Rect::new(r.x0 - margin, r.y0 - margin, r.x1 + margin, r.y1 + margin);
    let reach = grow(canvas);
    let (lo, hi) = pts.iter().fold(((f32::INFINITY, f32::INFINITY), (f32::NEG_INFINITY, f32::NEG_INFINITY)), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    // Clamped before the cast, so a point far off the canvas can't wrap.
    let cx = |v: f32| v.clamp(reach.x0 as f32, reach.x1 as f32) as i32;
    let cy = |v: f32| v.clamp(reach.y0 as f32, reach.y1 as f32) as i32;
    grow(Rect::new(cx(lo.0.floor()), cy(lo.1.floor()), cx(hi.0.ceil()), cy(hi.1.ceil()))).intersect(&reach)
}

/// The most bytes per window pixel an Outline Fill holds at once: the polygon's `f32` coverage and
/// each region's 8-bit mask; the stroke's grown and shrunk copies and their difference; the
/// feather's output and pass buffer; the unfeathered interior Average reads; Dissolve's resolved
/// masks; and the composite Average renders with its weighted copy (`[f32; 4]` each).
fn outline_bytes_per_px(fill: bool, stroke: bool, feather: bool, inside: bool, dissolve: bool, average: bool) -> u64 {
    let regions = u64::from(fill) + u64::from(stroke);
    4 + regions
        + if stroke { 12 } else { 0 }
        + if feather { 8 } else { 0 }
        + if inside { 5 } else { 0 }
        + if dissolve { regions } else { 0 }
        + if average { 32 } else { 0 }
}

/// The Outline Fill's alert in a Bitmap document, worded as the Paint Bucket's.
pub const OUTLINE_BITMAP_REFUSAL: &str =
    "Could not use the outline fill because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// Refuse modes the operation cannot maintain, before an invalid command settles a floating selection.
pub(crate) fn outline_fill_mode_refusal(s: &Session, p: &Value) -> Result<()> {
    let Some(doc_mode) = s.active().map(|st| st.doc.mode) else { return Ok(()) };
    if doc_mode == ColorMode::Bitmap {
        return Err(EngineError::Other(OUTLINE_BITMAP_REFUSAL.into()));
    }
    if b(p, "newLayer", false) {
        if let Some(why) = photocraft_engine_core::new_layer::mode_refusal(doc_mode) {
            return Err(EngineError::Other(why.into()));
        }
    } else if doc_mode == ColorMode::Indexed && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels {
        return Err(EngineError::Other("Outline Fill is unavailable for pixels in Indexed Color. Convert the image to RGB Color to fill pixels.".into()));
    }
    Ok(())
}

/// Clear with a mask, an alpha channel or the Quick Mask targeted: they have no transparency to erase to.
pub const OUTLINE_CLEAR_REFUSAL: &str =
    "Could not use the outline fill because Clear only erases a layer's pixels. Target the layer's pixels, or fill with black instead.";

/// Average over an outline with nothing opaque inside it (on an empty layer, say): there is no
/// colour to fill with, so nothing changes.
pub const OUTLINE_AVERAGE_EMPTY: &str =
    "Could not fill with the average color because there are no pixels inside the outline. Turn on All Layers to average what you see.";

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
    let coverage = photocraft_algo::selection::lasso_window(pts, canvas, window, anti_alias);
    let mask: Vec<u8> = coverage.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    mask.iter().any(|&v| v > 0).then_some(Region { bbox: window, mask })
}

/// `region` with Dissolve's decision made per pixel (#17526): a pixel takes the fill, at full strength, when its coverage
/// × opacity × selection passes the fixed canvas map, and none otherwise. `None` when no pixel passes.
fn dissolve_region(region: &Region, opacity: f32, selection: Option<&photocraft_raster::Surface>) -> Option<Region> {
    let bbox = region.bbox;
    let mask: Vec<u8> = (bbox.y0..bbox.y1)
        .flat_map(|y| (bbox.x0..bbox.x1).map(move |x| (x, y)))
        .map(|(x, y)| {
            let strength = opacity * region.at(x, y) * selection.map_or(1.0, |m| m.sample_channel(x, y, 0));
            if strength > 0.0 && photocraft_color::dissolve_paints(x, y, strength) { 255 } else { 0 }
        })
        .collect();
    mask.iter().any(|&v| v > 0).then_some(Region { bbox, mask })
}

/// Whether any pixel `region` covers is at least partly selected in `selection`.
fn overlaps(region: &Region, selection: &photocraft_raster::Surface) -> bool {
    any_outline_pixel(region, |x, y| selection.sample_channel(x, y, 0) > 0.0)
}

fn any_outline_pixel(region: &Region, accepts: impl Fn(i32, i32) -> bool) -> bool {
    let w = region.bbox.width() as usize;
    region.mask.iter().enumerate().any(|(i, &v)| {
        let (x, y) = (region.bbox.x0 + (i % w) as i32, region.bbox.y0 + (i / w) as i32);
        v > 0 && accepts(x, y)
    })
}

/// The reference's alert for a Classic gradient in an Indexed Color document (#17536).
pub const GRADIENT_INDEXED_ERROR: &str =
    "Could not use the gradient tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";

/// The reference's alert for a Classic gradient in a Bitmap document (#17540).
pub const GRADIENT_BITMAP_ERROR: &str =
    "Could not use the gradient tool because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// RGB 32-bit can't draw the 12 modes its dropdown greys (#17531). Lab and Grayscale draw every
/// mode, also the ones greyed there, so only RGB 32-bit is checked.
fn check_gradient_mode(s: &Session, mode: FillMode) -> Result<()> {
    if let FillMode::Blend(blend) = mode
        && let Some(st) = s.active()
        && st.doc.mode == photocraft_color::ColorMode::Rgb
        && st.doc.depth == photocraft_color::SampleType::F32
    {
        crate::pixel_fill::check_mode_available("paint.gradient", &st.doc, blend)?;
    }
    Ok(())
}

/// A Classic gradient on pixels in an Indexed Color (#17536) or Bitmap (#17540) document is refused.
/// Measured on pixels only: a mask, alpha channel or Quick Mask keeps today's behaviour. The Bitmap
/// refusal is the Classic gradient's: a `"classic": false` call (Gradient mode, not measured there)
/// keeps painting.
fn check_gradient_indexed(s: &Session, p: &Value) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    match s.active().map(|st| st.doc.mode) {
        Some(photocraft_color::ColorMode::Indexed) => Err(EngineError::Other(GRADIENT_INDEXED_ERROR.into())),
        Some(photocraft_color::ColorMode::Bitmap) if p.get("classic").and_then(Value::as_bool) != Some(false) => {
            Err(EngineError::Other(GRADIENT_BITMAP_ERROR.into()))
        }
        _ => Ok(()),
    }
}

/// [`check_gradient_indexed`] and [`check_gradient_mode`] for `paint.gradient`'s params, checked as
/// the command is admitted, so a refused gradient leaves a floating selection floating. Params
/// `gradient` rejects for another reason pass here and get that error from it.
pub(crate) fn gradient_mode_refusal(s: &Session, p: &Value) -> Result<()> {
    check_gradient_indexed(s, p)?;
    match fill_mode(p, "paint.gradient", false) {
        Ok(mode) => check_gradient_mode(s, mode),
        Err(_) => Ok(()),
    }
}

fn gradient(s: &mut Session, p: &Value) -> Result<Value> {
    check_gradient_indexed(s, p)?;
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
    let target = crate::channel_cmds::target_of(p);
    let mode = fill_mode(p, "paint.gradient", true)?;
    // Classic tool (true/omitted) on a Normal 32-bit RGB mask: colour stops become grey working-
    // space levels before the method bake. Gradient mode and non-Normal blends keep today's path
    // except Gradient-mode greys, which use the same CMS grey (#18671).
    let rgb32_mask = target == crate::channel_cmds::Target::Mask
        && matches!(mode, FillMode::Blend(photocraft_color::BlendMode::Normal))
        && s.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb && st.doc.depth == SampleType::F32);
    let classic_tool = p.get("classic") != Some(&Value::Bool(false));
    // The mask's levels are converted on the colour stops alone, before the opacity stops join
    // them: the conversion is not linear, so converting the in-between stops would bend the ramp.
    // So are the tones an 8- or 16-bit Grayscale document paints its colours with, Edit > Fill's (#32934), except for
    // the methods that blend in RGB: those convert the finished ramp.
    let method_param = p.get("method");
    let method = method_param.and_then(Value::as_str).and_then(photocraft_io::GradientMethod::from_name);
    let tones = GrayTones::new(s, target);
    let convert =
        |cs: gradients::Stops| if rgb32_mask { rgb32_mask_convert_stops(s, cs, classic_tool) } else { GrayTones::pre_stops(tones.as_ref(), method, cs) };
    // A preset (`gradient`), explicit `stops`, or the current gradient (Gradients panel); the
    // legacy `colors` list spaces its colours evenly. Explicit `transparency` applies to all.
    let stops: Vec<(f32, [f32; 4])> = match gradients::tool_fill_stops(s, p)? {
        Some((colors, opacity)) => {
            let cs = colors
                .into_iter()
                .map(|(t, c)| {
                    let [r, g, b] = c.to_rgb();
                    (t, [r, g, b, 1.0])
                })
                .collect();
            gradients::apply_opacity(convert(cs), &opacity)
        }
        None => {
            let colors: Vec<[f32; 4]> =
                p.get("colors").and_then(Value::as_array).map(|a| a.iter().map(|v| color(Some(v), fg)).collect()).unwrap_or_else(|| vec![fg, bg]);
            let n = colors.len();
            let cs = colors.into_iter().enumerate().map(|(i, c)| (if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 }, c)).collect();
            gradients::apply_opacity(convert(cs), &gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default())
        }
    };
    // Transparency off (`useTransparency: false`, the options bar's checkbox, #12009): the gradient's
    // opacity stops are ignored and every colour is opaque. A non-bool value keeps the default, on.
    let use_transparency = b(p, "useTransparency", true);
    let stops: Vec<(f32, [f32; 4])> = if use_transparency { stops } else { stops.into_iter().map(|(t, c)| (t, [c[0], c[1], c[2], 1.0])).collect() };
    // Photoshop's interpolation (`method`, with `smoothness` 0..=100, default 100) baked into dense
    // stops, as for Gradient Overlay: Photoshop 27.11's Classic black → white is 0.037 at t = 1/16
    // where straight stops give 0.0625.
    // An 8- or 16-bit layer mask of an RGB document takes its colours as working-gray levels (#17547, #17548).
    let mask_grey = MaskGrey::new(s, target, method, classic_tool);
    let stops = MaskGrey::pre_stops(mask_grey.as_ref(), stops);
    let mask_ramp = MaskGrey::is_ramp(mask_grey.as_ref());
    // Colours left here blend in RGB and take their tones after the bake; grays have theirs already.
    let tones = GrayTones::left_for(tones, &stops);
    let (gray_channel, mut stops) = gray_channel_stops(s, classic_tool && tones.is_none(), target, mode, stops);
    // Measured Classic Gradient tool on a Normal 32-bit Grayscale mask (#18672). Gradient mode
    // and non-Normal blends were not measured and keep today's Rec. 601 path.
    let gray32_mask_linear = target == crate::channel_cmds::Target::Mask
        && p.get("classic") != Some(&Value::Bool(false))
        && matches!(mode, FillMode::Blend(photocraft_color::BlendMode::Normal))
        && s.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale && st.doc.depth == SampleType::F32);
    // On that target the Linear method matches Classic; Smooth / Perceptual at 100 % Smoothness use
    // measured linear-light Y tables instead of the RGB bake (#18672).
    let bake_method = match method {
        Some(photocraft_io::GradientMethod::Linear) if gray32_mask_linear => Some(photocraft_io::GradientMethod::Classic),
        other => other,
    };
    let smoothness = (f(p, "smoothness", 100.0) / 100.0).clamp(0.0, 1.0);
    let gray32_eased = gray32_mask_linear && smoothness >= 1.0;
    // Stripes holds the first colour up to the second stop, so swapping stops differs from Reverse.
    let mut reverse = b(p, "reverse", false);
    let linear_light = method.is_some_and(|m| m != photocraft_io::GradientMethod::Stripes)
        && target == crate::channel_cmds::Target::Pixels
        && s.active().is_some_and(|st| matches!((st.doc.mode, st.doc.depth), (ColorMode::Rgb | ColorMode::Grayscale, SampleType::F32)))
        && normalize_black_to_white(&mut stops, &mut reverse);
    let dither = GradientDither::from(b(p, "dither", true)); // Photoshop dithers by default.
    // The CMYK profile was measured for two opaque colour stops, Dither off and Smoothness 100 only;
    // other gradients keep the built-in conversion (#28529). Read before the stops are baked.
    let profile_measured = dither == GradientDither::Off && smoothness >= 1.0 && stops.len() == 2 && stops.iter().all(|(_, c)| c[3] >= 1.0);
    // The Classic method blends inks between these two stops (#28532).
    let blends_inks = profile_measured && classic_tool && method == Some(photocraft_io::GradientMethod::Classic);
    let ink_ends = classic_ink_ends(&stops, target, mode).filter(|_| blends_inks);
    // 16- and 32-bit masks of an RGB document bake the method's ramp in luminance (#19361). Other
    // blend modes on a 32-bit mask were not measured and keep their path.
    let tool = deep_mask_ramp::Tool { method, classic: classic_tool, use_transparency, smoothness, normal_float: rgb32_mask };
    let deep_mask = deep_mask_ramp::stops(s, p, tool, &stops, [fg, bg])?;
    let (stops, dither) = match bake_method {
        Some(_) if deep_mask.is_some() => (deep_mask.unwrap_or_default(), dither),
        Some(photocraft_io::GradientMethod::Smooth) if gray32_eased => {
            (gray32_mask_eased_stops(s, p, fg, &GRAY32_SMOOTH_Y, Some(&GRAY32_SMOOTH_OPACITY_FADE))?, dither)
        }
        Some(photocraft_io::GradientMethod::Perceptual) if gray32_eased => (gray32_mask_eased_stops(s, p, fg, &GRAY32_PERCEPTUAL_Y, None)?, dither),
        // Measured at 100 % Smoothness only; lower values keep the neutral bake below.
        Some(m @ (photocraft_io::GradientMethod::Smooth | photocraft_io::GradientMethod::Perceptual)) if gray_channel && smoothness >= 1.0 => {
            (gray_eased_stops(&stops, m), dither)
        }
        Some(m) if stops.len() >= 2 => {
            let rgb8_pixels = matches!(m, photocraft_io::GradientMethod::Smooth | photocraft_io::GradientMethod::Perceptual)
                && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
                && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::U8);
            let neutral_linear =
                rgb8_pixels && shape == GradientShape::Linear && stops.iter().all(|(_, [r, g, b, _])| r == g && g == b && (0.0..=1.0).contains(r));
            // With transparency off there is no opacity curve to bake apart.
            let split_opacity = use_transparency && m == photocraft_io::GradientMethod::Smooth && smoothness >= 1.0;
            let source = if neutral_linear || split_opacity { gradients::tool_fill_stops(s, p)? } else { None };
            let colors = source.as_ref().map_or(&[][..], |(colors, _)| colors.as_slice());
            let ends = colors.first().zip(colors.last());
            // Preserve each edge independently. Coincident stops at that edge can encode a hard transition.
            let plateau_ends = ends.filter(|_| neutral_linear).map(|(first, last)| {
                let first = colors.get(1).filter(|next| next.0 > first.0).map(|_| *first);
                let last = colors.iter().rev().nth(1).filter(|prev| prev.0 < last.0).map(|_| *last);
                [first, last]
            });
            let dither = if neutral_linear && dither == GradientDither::On {
                // Opacity knots and the baked sample grid can extend past the original colour stops.
                let (start, end) = ends.map_or((0.0, 1.0), |(first, last)| (first.0, last.0));
                GradientDither::RampOnly { start, end }
            } else {
                dither
            };
            // Smooth at 100 % Smoothness bakes the colour and opacity stops apart: the colours by
            // the method, the opacity by Smooth's measured transparency curve (#12010). Merged
            // stops would take the nearest stop's alpha. Other Smoothness values keep that path;
            // the other methods use straight opacity between the merged stops until measured.
            let split = if split_opacity { split_stops(source, p, fg)? } else { None };
            let split = MaskGrey::pre_split(mask_grey.as_ref(), split);
            let mut baked = match split {
                Some(split)
                    if target == crate::channel_cmds::Target::Mask
                        && s.active().is_some_and(|st| {
                            matches!(st.doc.mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab)
                                && matches!(st.doc.depth, SampleType::U8 | SampleType::U16)
                        }) =>
                {
                    smooth_split_stops_with(split, photocraft_io::gradient_bake::bake_smooth_mask_opacity, mask_ramp)
                }
                Some(split) if rgb8_pixels => smooth_split_stops_with(split, photocraft_io::bake_gradient_smooth_opacity, true),
                Some(split) => smooth_split_stops(split),
                None => {
                    // In a 32-bit document Linear and Classic are one ramp: Classic's curve in linear light.
                    let m = if linear_light && m == photocraft_io::GradientMethod::Linear { photocraft_io::GradientMethod::Classic } else { m };
                    let colors = stops.iter().map(|(t, c)| (*t, photocraft_color::Color::rgba(c[0], c[1], c[2], c[3]))).collect();
                    let mids = vec![0.5; stops.len() - 1];
                    let baked = if rgb8_pixels || mask_ramp || gray_channel {
                        photocraft_io::gradient_bake::bake_rgb8_tool(colors, &mids, smoothness, m)
                    } else if m == photocraft_io::GradientMethod::Smooth {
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
            };
            if let Some(ends) = plateau_ends.filter(|ends| ends.iter().any(Option::is_some)) {
                retain_gradient_plateaus(&mut baked, ends);
            }
            (baked, dither)
        }
        _ => (stops, dither),
    };
    // The method's RGB ramp, each colour stored as its working gray (#17547).
    let stops = MaskGrey::post_stops(mask_grey.as_ref(), stops);
    let stops = GrayTones::stops(tones.as_ref(), stops);
    // Flat / straight stops only — Classic already matches RGB32 display-referred levels.
    let stops = if gray32_mask_linear && bake_method.is_none() { gray32_mask_flat_stops(s, p, fg, bg)? } else { stops };
    let stops = match (linear_light, method) {
        // The Smooth table was measured at Smoothness 100 only; lower values convert the baked
        // ramp, so Smoothness 99 and 100 stay close (#23963).
        (true, Some(photocraft_io::GradientMethod::Smooth)) if f(p, "smoothness", 100.0) >= 100.0 => smooth_black_to_white_in_linear_light(),
        (true, Some(photocraft_io::GradientMethod::Smooth | photocraft_io::GradientMethod::Perceptual)) => in_linear_light(&stops),
        // Classic is its curve in linear light already; Linear was baked as Classic.
        _ => stops,
    };
    let opacity = opacity(p, "paint.gradient")?;
    // Masks and channels have no transparency to paint behind: Behind would change nothing there.
    if mode == FillMode::Behind && target != crate::channel_cmds::Target::Pixels {
        return Err(EngineError::BadParams { cmd: "paint.gradient".into(), msg: "mode `behind` paints only a layer's pixels, not a mask or channel".into() });
    }
    // Clear on a mask or channel was not measured against the reference (#17532): refuse it.
    if mode == FillMode::Clear && target != crate::channel_cmds::Target::Pixels {
        return Err(EngineError::BadParams { cmd: "paint.gradient".into(), msg: "mode `clear` erases only a layer's pixels, not a mask or channel".into() });
    }
    check_gradient_mode(s, mode)?;
    let layer = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|st| st.active_layer) };
    // The ramp becomes inks through the document's own CMYK profile, as the Brush's colour does (#28529).
    // 32-bit CMYK and the gradients that were not measured keep the built-in conversion.
    let cmyk = (profile_measured && s.active().is_some_and(|st| st.doc.mode == ColorMode::Cmyk && st.doc.depth != SampleType::F32))
        .then(|| crate::brush_cmds::doc_cmyk_space(s))
        .flatten();
    let (stops, ink_stops) = classic_ink_ramp(s, p, cmyk.as_ref(), ink_ends, stops)?;
    s.edit(step_name(s, p), |doc, _| {
        // The measured 50% setting uses 8-bit source coverage for these layer masks and Classic pixel gradients.
        // Dissolve's strength already counts in 8-bit levels: it keeps 50 %, so its pixels are the same at
        // every depth and a higher opacity never paints fewer (#18665).
        let opacity = if p.get("opacity").and_then(Value::as_f64) == Some(50.0)
            && mode != FillMode::Blend(photocraft_color::BlendMode::Dissolve)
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
        let doc_mode = Some(doc.mode);
        // An ink channel stores ink: the gradient goes over its tone, then back to ink (#27163), as a paste does.
        let ink = crate::channel_cmds::is_spot_target(doc, p);
        let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
        // Clear with Lock Transparent Pixels was not measured (#17532): refuse it rather than
        // erase nothing. The edit is dropped, so no History step is recorded.
        if mode == FillMode::Clear && lock {
            return Err(EngineError::BadParams {
                cmd: "paint.gradient".into(),
                msg: "mode `clear` can't erase a layer with Lock Transparent Pixels on".into(),
            });
        }
        let paint = |surf: &mut photocraft_raster::Surface, area: Rect| {
            photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
                photocraft_algo::paint::in_document_mode(doc_mode, || {
                    paint_gradient_inks(surf, area, from, to, shape, &stops, ink_stops.as_deref(), reverse, opacity, mode, dither, sel.as_ref(), lock);
                });
            });
        };
        if ink {
            for piece in pieces(area) {
                paint_over_tone(surf, piece, paint)?;
            }
        } else {
            paint(surf, area);
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The two stops a Classic gradient blends in inks (#28532): only Normal on a layer's pixels was measured.
fn classic_ink_ends(stops: &[(f32, [f32; 4])], target: crate::channel_cmds::Target, mode: FillMode) -> Option<[(f32, [f32; 4]); 2]> {
    let measured = target == crate::channel_cmds::Target::Pixels && mode == FillMode::Blend(photocraft_color::BlendMode::Normal);
    match *stops {
        [a, b] if measured && a.0 < b.0 => Some([a, b]),
        _ => None,
    }
}

/// The ramp as RGB, and as inks for a gradient that blends `ends` in a document's inks; otherwise
/// `stops` as they are. An end that is the foreground or background keeps the inks it was picked as.
fn classic_ink_ramp(
    s: &Session,
    p: &Value,
    space: Option<&std::sync::Arc<photocraft_color::convert::CmykSpace>>,
    ends: Option<[(f32, [f32; 4]); 2]>,
    stops: gradients::Stops,
) -> Result<(gradients::Stops, Option<gradients::Stops>)> {
    let Some((space, ends)) = space.zip(ends) else { return Ok((stops, None)) };
    let picked = match gradients::tool_stop_roles(s, p)?[..] {
        [a, b] => [a, b].map(|role| role.and_then(|role| s.tools.picked_role_cmyk(role))),
        _ => [None; 2],
    };
    let (rgb, inks) = classic_ink_stops(space, ends, picked);
    Ok((rgb, Some(inks)))
}

/// A Classic gradient's ramp in a CMYK document whose profile is `space` (#28532), as RGB and as inks.
/// The two `ends` become inks first, unless `picked` has the inks an end was picked as; then each ink
/// runs on its own from one end to the other.
fn classic_ink_stops(
    space: &std::sync::Arc<photocraft_color::convert::CmykSpace>,
    [(t0, a), (t1, b)]: [(f32, [f32; 4]); 2],
    picked: [Option<[f32; 4]>; 2],
) -> (gradients::Stops, gradients::Stops) {
    use photocraft_color::convert::{cmyk_to_rgb, rgb_to_cmyk, with_cmyk_space};
    const STEPS: usize = 96;
    with_cmyk_space(Some(space), || {
        let inks = |[r, g, b, _]: [f32; 4], picked: Option<[f32; 4]>| picked.unwrap_or_else(|| rgb_to_cmyk([r, g, b]));
        let (a, b) = (inks(a, picked[0]), inks(b, picked[1]));
        (0..=STEPS)
            .map(|k| {
                let u = k as f32 / STEPS as f32;
                let w = photocraft_compose::gradient_fill::classic_weight(u);
                let ink: [f32; 4] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * w);
                let [r, g, b] = cmyk_to_rgb(ink);
                let t = t0 + (t1 - t0) * u;
                ((t, [r, g, b, 1.0]), (t, ink))
            })
            .unzip()
    })
}

/// `area` in pieces of up to 16 tiles side by side, for [`paint_over_tone`]: `paint` runs the tiles of a piece in
/// parallel, and the copies of a piece stay small however wide the canvas is.
fn pieces(area: Rect) -> impl Iterator<Item = Rect> {
    const WIDTH: i32 = 16 * TILE_SIZE;
    let steps = |from: i32, to: i32, size: i32| from.div_euclid(size)..=(to - 1).div_euclid(size);
    let columns = steps(area.x0, area.x1, WIDTH);
    steps(area.y0, area.y1, TILE_SIZE)
        .flat_map(move |ty| columns.clone().map(move |tx| Rect::new(tx * WIDTH, ty * TILE_SIZE, (tx + 1) * WIDTH, (ty + 1) * TILE_SIZE).intersect(&area)))
}

/// Runs `paint` on `area`, one of the [`pieces`], of an ink channel over the tone of its ink (#27163). A sample that
/// `paint` left alone (a selection hole, zero coverage) goes back as it was stored: turning it over twice can move a
/// 32-bit value by a rounding step. A tile left without ink is not stored.
fn paint_over_tone(surf: &mut photocraft_raster::Surface, area: Rect, paint: impl Fn(&mut photocraft_raster::Surface, Rect)) -> Result<()> {
    let read = |surf: &photocraft_raster::Surface| crate::allocation::read_region(surf, area, "painting a gradient in an ink channel");
    let ink = read(surf)?;
    crate::channel_cmds::invert_region(surf, area)?;
    let tone = read(surf)?;
    paint(surf, area);
    let mut painted = read(surf)?;
    for ((now, ink), tone) in painted.iter_mut().zip(&ink).zip(&tone) {
        *now = if *now == *tone { *ink } else { 1.0 - *now };
    }
    surf.try_write_region(area, &painted)?;
    surf.prune_in(area);
    Ok(())
}

/// How the gradient's colours reach an 8- or 16-bit layer mask of an RGB document (#17547, #17548).
///
/// A Classic draw (the Classic tool, `classic` true or omitted) turns each colour stop into its
/// working-gray level through `craft-cms` (the document's RGB profile to Color Settings' Gray,
/// relative colorimetric with black point compensation): RGB 128 stores 105 with the default
/// Dot Gain 20 %, red 107, where Rec. 601 luma gives 128 and 76 (#17548). Gradient mode keeps
/// luma for its stops.
///
/// With the default Dot Gain 20 % gray, an 8-bit mask and the Smooth, Perceptual or Linear method
/// (`ramp`), the method's ramp is baked in RGB as on pixels and each baked colour is stored as its
/// working gray: black → white Smooth stores 77 at the midpoint, the gray of the RGB ramp's 99
/// (#17547). Gradient mode's stops first become the RGB colour of their luma's gray tone, so a
/// red → blue ramp runs 76 … 28. Other gray spaces and Stripes keep today's bake; an RGB document's
/// 16- and 32-bit masks have their own ramp ([`deep_mask_ramp`]).
///
/// An 8- or 16-bit Grayscale document's mask stores what an RGB document's Classic draw stores, in
/// both modes: the colours are converted to the document's gray (RGB 128 → 105, red → 107; the
/// working RGB to its gray, #18673). A Grayscale document whose profile is not the Gray working
/// space was not measured and keeps luma.
struct MaskGrey {
    to_grey: std::sync::Arc<craft_cms::Transform>,
    /// Working gray → the document's RGB, for Gradient mode's stops on the `ramp` path.
    from_grey: Option<std::sync::Arc<craft_cms::Transform>>,
    ramp: bool,
}

impl MaskGrey {
    fn new(s: &Session, target: crate::channel_cmds::Target, method: Option<photocraft_io::GradientMethod>, classic_tool: bool) -> Option<Self> {
        use crate::color_cmds::ColorExt;
        use photocraft_io::GradientMethod as M;
        if target != crate::channel_cmds::Target::Mask || method == Some(M::Stripes) {
            return None;
        }
        let st = s.active()?;
        if !matches!(st.doc.depth, SampleType::U8 | SampleType::U16) {
            return None;
        }
        let gray = s.color().working(ColorMode::Grayscale);
        let rgb = match st.doc.mode {
            ColorMode::Rgb => s.color().document_profile(&st.doc),
            // Gradient mode converts as Classic does here (#18673).
            ColorMode::Grayscale if s.color().document_profile(&st.doc) == gray => s.color().working(ColorMode::Rgb),
            _ => return None,
        };
        let classic_tool = classic_tool || st.doc.mode == ColorMode::Grayscale;
        let dot_gain = s.color().settings.working_gray == craft_cms::Builtin::DotGain20Compat.id();
        let ramp = dot_gain && st.doc.depth == SampleType::U8 && matches!(method, Some(M::Smooth | M::Perceptual | M::Linear));
        if !ramp && !classic_tool {
            return None;
        }
        let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
        let to_grey = craft_cms::cached(&rgb, &gray, opts).ok()?;
        let from_grey = if ramp && !classic_tool { Some(craft_cms::cached(&gray, &rgb, opts).ok()?) } else { None };
        Some(Self { to_grey, from_grey, ramp })
    }

    /// `c` as its working-gray level, in all three channels; a failed conversion keeps luma.
    fn grey(&self, c: [f32; 4]) -> [f32; 4] {
        let mut out = [0.0f32; 16];
        let g = match self.to_grey.eval(&[c[0], c[1], c[2]], &mut out) {
            Ok(_) if out[0].is_finite() => out[0].clamp(0.0, 1.0),
            _ => photocraft_color::convert::rgb_to_gray([c[0], c[1], c[2]]).clamp(0.0, 1.0),
        };
        [g, g, g, c[3]]
    }

    /// A colour stop as the bake takes it.
    fn pre(&self, c: [f32; 4]) -> [f32; 4] {
        match (&self.from_grey, self.ramp) {
            // Gradient mode: the stop's luma as a gray tone, in RGB for the method's ramp.
            (Some(back), _) => {
                let luma = photocraft_color::convert::rgb_to_gray([c[0], c[1], c[2]]).clamp(0.0, 1.0);
                let mut out = [0.0f32; 16];
                match back.eval(&[luma], &mut out) {
                    Ok(_) if out[..3].iter().all(|v| v.is_finite()) => [out[0].clamp(0.0, 1.0), out[1].clamp(0.0, 1.0), out[2].clamp(0.0, 1.0), c[3]],
                    _ => [luma, luma, luma, c[3]],
                }
            }
            // Classic tool, method ramp: the colours are baked as they are and converted after.
            (None, true) => c,
            // Classic tool, otherwise: the stop's gray level, interpolated as it is.
            (None, false) => self.grey(c),
        }
    }

    fn pre_color(&self, c: photocraft_color::Color) -> photocraft_color::Color {
        let rgb = c.to_rgb();
        let [r, g, b, a] = self.pre([rgb[0], rgb[1], rgb[2], c.alpha]);
        photocraft_color::Color::rgba(r, g, b, a)
    }

    fn is_ramp(m: Option<&Self>) -> bool {
        m.is_some_and(|m| m.ramp)
    }

    /// The colour stops as the bake takes them; no mask conversion keeps them.
    fn pre_stops(m: Option<&Self>, stops: gradients::Stops) -> gradients::Stops {
        match m {
            Some(m) => stops.into_iter().map(|(t, c)| (t, m.pre(c))).collect(),
            None => stops,
        }
    }

    /// Smooth's colour and opacity stops kept apart, the colours as the bake takes them.
    fn pre_split(m: Option<&Self>, split: Option<gradients::FillStops>) -> Option<gradients::FillStops> {
        match (m, split) {
            (Some(m), Some((cs, os))) => Some((cs.into_iter().map(|(t, c)| (t, m.pre_color(c))).collect(), os)),
            (_, split) => split,
        }
    }

    /// The baked ramp on the `ramp` path: each colour as its working gray.
    fn post_stops(m: Option<&Self>, stops: gradients::Stops) -> gradients::Stops {
        match m.filter(|m| m.ramp) {
            Some(m) => stops.into_iter().map(|(t, c)| (t, m.grey(c))).collect(),
            None => stops,
        }
    }
}

/// Colour stops for a 32-bit RGB layer mask (#18671): greys (and every Classic-tool colour) go
/// through Linear sRGB → the Dot Gain 20 % working gray; Gradient-mode chromatic stops use HSL
/// lightness (red → 0.5). Other working grays keep Rec. 601 luma.
fn rgb32_mask_convert_stops(s: &Session, stops: Vec<(f32, [f32; 4])>, classic_tool: bool) -> Vec<(f32, [f32; 4])> {
    stops
        .into_iter()
        .map(|(t, c)| {
            let g = rgb32_mask_level(s, [c[0], c[1], c[2]], classic_tool);
            (t, [g, g, g, c[3]])
        })
        .collect()
}

fn rgb32_mask_level(s: &Session, rgb: [f32; 3], classic_tool: bool) -> f32 {
    let grey = (rgb[0] - rgb[1]).abs() <= 1e-5 && (rgb[1] - rgb[2]).abs() <= 1e-5;
    if !classic_tool && !grey {
        let mx = rgb[0].max(rgb[1]).max(rgb[2]);
        let mn = rgb[0].min(rgb[1]).min(rgb[2]);
        return ((mx + mn) * 0.5).clamp(0.0, 1.0);
    }
    rgb32_mask_dot_gain(s, rgb).unwrap_or_else(|| photocraft_color::convert::rgb_to_gray(rgb).clamp(0.0, 1.0))
}

fn rgb32_mask_dot_gain(s: &Session, rgb: [f32; 3]) -> Option<f32> {
    use crate::color_cmds::ColorExt;
    use std::sync::Arc;
    let default_gray = craft_cms::Builtin::DotGain20Compat;
    if s.color().settings.working_gray != default_gray.id() {
        return None;
    }
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    // 32-bit documents treat the authored stop numbers as linear light; Dot Gain 20 % is the
    // default gray working space (#18671 oracles: RGB 128 → 0.6725, red → 0.4210).
    let src = Arc::new(craft_cms::Builtin::LinearSrgb.profile().clone());
    let dst = s.color().working(ColorMode::Grayscale);
    let t = craft_cms::cached(&src, &dst, opts).ok()?;
    let mut out = [0.0f32; 16];
    t.eval(&rgb, &mut out).ok()?;
    out[0].is_finite().then_some(out[0].clamp(0.0, 1.0))
}

/// The gray an 8- or 16-bit Grayscale document paints a gradient's colours with on a layer's pixels: Edit > Fill's
/// ([`crate::color_cmds::swatch_in_doc`]), not the luma an RGB pixel is stored with (#32934). `None` for other targets
/// and documents, 32-bit Grayscale included (not measured).
struct GrayTones(crate::color_cmds::SwatchGray);

impl GrayTones {
    fn new(s: &Session, target: crate::channel_cmds::Target) -> Option<Self> {
        let gray = target == crate::channel_cmds::Target::Pixels
            && s.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale && matches!(st.doc.depth, SampleType::U8 | SampleType::U16));
        if gray { crate::color_cmds::SwatchGray::of(s).map(Self) } else { None }
    }

    /// `stops` before the method's bake: as their grays, except for the methods that blend colours in RGB.
    fn pre_stops(tones: Option<&Self>, method: Option<photocraft_io::GradientMethod>, stops: gradients::Stops) -> gradients::Stops {
        use photocraft_io::GradientMethod as M;
        if matches!(method, Some(M::Smooth | M::Perceptual | M::Linear)) { stops } else { Self::stops(tones, stops) }
    }

    /// The tones a ramp of `stops` still has to take after its bake: `None` when they are all gray.
    fn left_for(tones: Option<Self>, stops: &[(f32, [f32; 4])]) -> Option<Self> {
        tones.filter(|_| !stops.iter().all(|(_, c)| is_gray(*c)))
    }

    /// Each colour as its gray; a gray keeps its level.
    fn stops(tones: Option<&Self>, stops: gradients::Stops) -> gradients::Stops {
        let Some(Self(gray)) = tones else { return stops };
        stops.into_iter().map(|(t, c)| (t, if is_gray(c) { c } else { gray.convert(c).unwrap_or(c) })).collect()
    }
}

fn is_gray(c: [f32; 4]) -> bool {
    c[0] == c[1] && c[1] == c[2]
}

/// Whether `paint.gradient` blends a Classic gradient (`classic`) in the Gray channel (#17542), with `stops` as grey
/// levels then. Measured for opaque stops in Normal mode on an 8- or 16-bit Grayscale document's pixels.
///
/// Gray stops do, and colours with the Classic method (or none, and Stripes), whose tones are blended ([`GrayTones`]).
/// Smooth, Perceptual and Linear blend colours in RGB instead, and each colour of the ramp gets its tone afterwards:
/// red to blue gives the reference application's 129 … 105 … 71 that way, where blending the two tones gives 99 in the
/// middle (#32934). CMYK keeps the RGB blend (its measured ramp has Y and K at 0 from the middle on), except for the
/// Classic method ([`classic_ink_stops`]).
fn gray_channel_stops(s: &Session, classic: bool, target: crate::channel_cmds::Target, mode: FillMode, stops: gradients::Stops) -> (bool, gradients::Stops) {
    let gray = classic
        && target == crate::channel_cmds::Target::Pixels
        && mode == FillMode::Blend(photocraft_color::BlendMode::Normal)
        && stops.iter().all(|(_, c)| c[3] >= 1.0)
        && s.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale && matches!(st.doc.depth, SampleType::U8 | SampleType::U16));
    if !gray {
        return (false, stops);
    }
    // With another gray profile, which has no measured tones, colours blend here in every method, as the luma the
    // document stores an RGB pixel with.
    let grey = |(t, c): (f32, [f32; 4])| {
        let g = photocraft_color::convert::rgb_to_gray([c[0], c[1], c[2]]);
        (t, [g, g, g, c[3]])
    };
    (true, stops.into_iter().map(grey).collect())
}

/// The reference application's Gray ink % at t = 0, 0.1, …, 1 of a black → white Classic gradient in an 8- or 16-bit
/// Grayscale document, Smooth and Perceptual at 100 % Smoothness (#17542).
const GRAY_SMOOTH_INK: [f32; 11] = [100.0, 96.9, 90.6, 82.0, 71.8, 61.2, 49.8, 36.9, 23.5, 10.6, 0.0];
const GRAY_PERCEPTUAL_INK: [f32; 11] = [100.0, 97.7, 92.6, 84.3, 73.7, 61.2, 47.5, 33.3, 20.0, 8.6, 0.0];

/// Dense stops for grey `stops` (an 8- or 16-bit Grayscale document's Gray channel, #17542): each segment eases in
/// lightness (the cube root of linear light, as an RGB document's neutral ramps) along the measured black → white
/// curve `ink`, read at its tenths and linear between them. Black → white gives the measured ramp; other greys keep
/// their ends and the curve's shape.
fn gray_eased_stops(stops: &[(f32, [f32; 4])], method: photocraft_io::GradientMethod) -> Vec<(f32, [f32; 4])> {
    use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
    let ink = if method == photocraft_io::GradientMethod::Perceptual { &GRAY_PERCEPTUAL_INK } else { &GRAY_SMOOTH_INK };
    let light = |g: f32| srgb_to_linear(g.clamp(0.0, 1.0)).cbrt();
    let knots = ink.map(|k| light(1.0 - k / 100.0));
    let ease = |u: f32| {
        let at = (u.clamp(0.0, 1.0) * 10.0).min(9.999);
        let i = at as usize;
        knots[i] + (knots[i + 1] - knots[i]) * (at - i as f32)
    };
    const STEPS: usize = 40;
    let mut out = Vec::with_capacity(stops.len() * STEPS + 1);
    for w in stops.windows(2) {
        let ((t0, a), (t1, b)) = (w[0], w[1]);
        let (l0, l1) = (light(a[0]), light(b[0]));
        let steps = if t1 > t0 { STEPS } else { 1 };
        for k in 0..steps {
            let u = k as f32 / steps as f32;
            let g = linear_to_srgb((l0 + (l1 - l0) * ease(u)).powi(3)).clamp(0.0, 1.0);
            out.push((t0 + (t1 - t0) * u, [g, g, g, a[3]]));
        }
    }
    if let Some(&last) = stops.last() {
        out.push(last);
    }
    out
}

/// Measured Smooth black→white Y on a 32-bit Grayscale mask (#18672), at t = 0, 1/20, …, 1.
const GRAY32_SMOOTH_Y: [f32; 21] = [
    0.0000, 0.0000, 0.0005, 0.0021, 0.0057, 0.0125, 0.0235, 0.0397, 0.0618, 0.0903, 0.1250, 0.1676, 0.2211, 0.2860, 0.3635, 0.4532, 0.5543, 0.6650, 0.7810,
    0.8968, 1.0000,
];

/// Measured Perceptual black→white Y on a 32-bit Grayscale mask (#18672).
const GRAY32_PERCEPTUAL_Y: [f32; 21] = [
    0.0000, 0.0000, 0.0002, 0.0012, 0.0035, 0.0083, 0.0172, 0.0315, 0.0531, 0.0838, 0.1250, 0.1779, 0.2431, 0.3200, 0.4085, 0.5061, 0.6098, 0.7163, 0.8199,
    0.9163, 1.0000,
];

/// Measured Smooth opacity fade (0→1 toward the transparent end) on a Gray32 mask (#18672).
const GRAY32_SMOOTH_OPACITY_FADE: [f32; 21] = [
    0.000000, 0.103300, 0.219300, 0.335400, 0.446100, 0.547300, 0.637000, 0.714500, 0.779400, 0.832900, 0.875500, 0.909691, 0.938223, 0.960297, 0.976527,
    0.987532, 0.994308, 0.997944, 0.999505, 0.999955, 1.000000,
];

/// CIE Y of linearised sRGB for a 32-bit Grayscale mask stop (#18672).
fn gray32_mask_stop_y(rgb: [f32; 3]) -> f32 {
    use photocraft_color::convert::{SRGB_TO_XYZ_D50, srgb_to_linear};
    let lin = rgb.map(srgb_to_linear);
    SRGB_TO_XYZ_D50[1][0] * lin[0] + SRGB_TO_XYZ_D50[1][1] * lin[1] + SRGB_TO_XYZ_D50[1][2] * lin[2]
}

/// Flat / straight stops: store CIE Y, keep stop alpha as given (#18672). The authored colour stops
/// become Y before the opacity stops merge in, so the samples that merge adds between them are
/// interpolated in Y too, and the same coverage gives the same colour curve however it is written.
fn gray32_mask_flat_stops(s: &Session, p: &Value, fg: [f32; 4], bg: [f32; 4]) -> Result<Vec<(f32, [f32; 4])>> {
    let y = |c: [f32; 4]| {
        let y = gray32_mask_stop_y([c[0], c[1], c[2]]);
        [y, y, y, c[3]]
    };
    Ok(match gradients::tool_fill_stops(s, p)? {
        Some((cs, os)) => gradients::apply_opacity(
            cs.into_iter()
                .map(|(t, c)| {
                    let rgb = c.to_rgb();
                    (t, y([rgb[0], rgb[1], rgb[2], c.alpha]))
                })
                .collect(),
            &os,
        ),
        None => {
            let colors: Vec<[f32; 4]> =
                p.get("colors").and_then(Value::as_array).map(|a| a.iter().map(|v| color(Some(v), fg)).collect()).unwrap_or_else(|| vec![fg, bg]);
            let n = colors.len();
            let cs = colors.into_iter().enumerate().map(|(i, c)| (if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 }, y(c))).collect();
            gradients::apply_opacity(cs, &gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default())
        }
    })
}

/// Smooth / Perceptual on a Gray32 mask: endpoint CIE Y densified with a measured Y ease; opacity
/// stays display-referred and may follow a measured fade (#18672).
fn gray32_mask_eased_stops(s: &Session, p: &Value, fg: [f32; 4], y_table: &[f32; 21], opacity_fade: Option<&[f32; 21]>) -> Result<Vec<(f32, [f32; 4])>> {
    let (colors, color_alpha, transparency) = match gradients::tool_fill_stops(s, p)? {
        Some((cs, os)) => {
            let colors: Vec<(f32, [f32; 3])> = cs.into_iter().map(|(t, c)| (t, c.to_rgb())).collect();
            (colors, Vec::new(), os)
        }
        None => {
            let raw: Vec<[f32; 4]> =
                p.get("colors").and_then(Value::as_array).map(|a| a.iter().map(|v| color(Some(v), fg)).collect()).unwrap_or_else(|| vec![fg]);
            let n = raw.len();
            let pos = |i: usize| if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };
            let colors: Vec<(f32, [f32; 3])> = raw.iter().enumerate().map(|(i, c)| (pos(i), [c[0], c[1], c[2]])).collect();
            let color_alpha: Vec<(f32, f32)> = raw.iter().enumerate().map(|(i, c)| (pos(i), c[3])).collect();
            let transparency = gradients::transparency_param(p, "paint.gradient")?.unwrap_or_default();
            (colors, color_alpha, transparency)
        }
    };
    let ys: Vec<(f32, f32)> = colors.iter().map(|(t, c)| (*t, gray32_mask_stop_y(*c))).collect();
    let cbrt = |y: f32| y.max(0.0).cbrt();
    let y_at = |u: f32| -> f32 {
        let first = ys.first().copied().unwrap_or((0.0, 0.0));
        if ys.len() < 2 || u <= first.0 {
            return first.1;
        }
        // At or past the last stop the last colour holds, also when coincident stops end the ramp.
        if let Some(&(_, y_last)) = ys.last().filter(|(t_last, _)| u >= *t_last) {
            return y_last;
        }
        for w in ys.windows(2) {
            let ((t0, a), (t1, b)) = (w[0], w[1]);
            if t0 < t1 && u <= t1 {
                let local = ((u - t0) / (t1 - t0)).clamp(0.0, 1.0);
                let e = gray32_table_at(y_table, local).max(0.0).cbrt();
                return (cbrt(a) + (cbrt(b) - cbrt(a)) * e).powi(3);
            }
        }
        ys.last().map(|s| s.1).unwrap_or(0.0)
    };
    // Between two neighbouring opacity stops the fade runs over that segment alone, as `y_at` does for the colour stops;
    // before the first and after the last stop the opacity holds. Legacy colour alpha and explicit `transparency`
    // evaluate from their own authored stops so helper subdivisions neither shift `ys` nor restart the fade.
    let ramp_at = |opacity: &[(f32, f32)], u: f32| -> f32 {
        let Some(&first) = opacity.first() else {
            return 1.0;
        };
        let varying = opacity.iter().any(|o| (o.1 - first.1).abs() > 1e-6);
        if !varying || opacity.len() < 2 || u <= first.0 {
            return first.1.clamp(0.0, 1.0);
        }
        for w in opacity.windows(2) {
            let ((t0, a), (t1, b)) = (w[0], w[1]);
            if t0 < t1 && u <= t1 {
                let local = ((u - t0) / (t1 - t0)).clamp(0.0, 1.0);
                let fade = opacity_fade.map_or(local, |fade| gray32_table_at(fade, local));
                return (a + (b - a) * fade).clamp(0.0, 1.0);
            }
        }
        opacity.last().map_or(first.1, |o| o.1).clamp(0.0, 1.0)
    };
    const N: usize = 600;
    Ok((0..=N)
        .map(|i| {
            let t = i as f32 / N as f32;
            let y = y_at(t);
            let a = (ramp_at(&color_alpha, t) * ramp_at(&transparency, t)).clamp(0.0, 1.0);
            (t, [y, y, y, a])
        })
        .collect())
}

fn gray32_table_at(table: &[f32; 21], t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0) * 20.0;
    let i = (x as usize).min(19);
    let f = x - i as f32;
    table[i] * (1.0 - f) + table[i + 1] * f
}

/// Preserve the end colours after baking, including when an edge falls between bake samples.
/// Added positions take their alpha from the finished opacity curve.
fn retain_gradient_plateaus(baked: &mut gradients::Stops, ends: [Option<(f32, photocraft_color::Color)>; 2]) {
    let ends = ends.map(|edge| edge.map(|(t, color)| (t, color.to_rgb())));
    let missing = ends.map(|edge| {
        let (t, [r, g, b]) = edge?;
        let index = baked.partition_point(|(position, _)| *position < t);
        if baked.get(index).is_some_and(|(position, _)| *position == t) {
            return None;
        }
        Some((index, (t, [r, g, b, sample_stops(baked, t)[3]])))
    });
    for (index, stop) in missing.into_iter().rev().flatten() {
        baked.insert(index, stop);
    }
    let [first, last] = ends;
    for (t, color) in baked {
        if let Some((start, rgb)) = first
            && *t <= start
        {
            color[..3].copy_from_slice(&rgb);
        } else if let Some((end, rgb)) = last
            && *t >= end
        {
            color[..3].copy_from_slice(&rgb);
        }
    }
}

/// The History step `p` makes: a drag names its target, pixels or layer mask (#12014), and on a layer mask
/// also its mode, Gradient (`"classic": false`) or Classic (#32949). The Quick Mask (#32949) and an ink
/// channel (#27163) are named as pixels are; every other target (an alpha channel, a filter mask; not
/// measured) keeps the command's own name.
pub(crate) fn step_name(s: &Session, p: &Value) -> &'static str {
    match crate::channel_cmds::target_of(p) {
        crate::channel_cmds::Target::Pixels | crate::channel_cmds::Target::QuickMask => GRADIENT_PIXELS_STEP,
        crate::channel_cmds::Target::Mask if p.get("classic") == Some(&Value::Bool(false)) => GRADIENT_MODE_MASK_STEP,
        crate::channel_cmds::Target::Mask => GRADIENT_MASK_STEP,
        _ if s.active().is_some_and(|st| crate::channel_cmds::is_spot_target(&st.doc, p)) => GRADIENT_PIXELS_STEP,
        _ => GRADIENT_STEP,
    }
}

/// The Gradient tool's step on a layer's own pixels.
pub(crate) const GRADIENT_STEP: &str = "Gradient";
/// The Classic gradient's step on a layer's own pixels (#12014).
pub(crate) const GRADIENT_PIXELS_STEP: &str = "Draw classic gradient";
/// The Classic gradient's step on a layer mask (#12014).
pub(crate) const GRADIENT_MASK_STEP: &str = "Draw classic gradient on mask";
/// Gradient mode's step on a layer mask (#17519, #32949).
pub(crate) const GRADIENT_MODE_MASK_STEP: &str = "Draw gradient on mask";

/// Smooth's colour and opacity stops baked apart, then joined. Both bakes sample the same
/// positions, so the alpha is multiplied in at each one: [`gradients::apply_opacity`] would cut
/// every interval into four (385 stops instead of 97), and `paint_gradient` scans the stops for
/// every pixel. Positions that differ still go through `apply_opacity`.
pub(crate) fn smooth_split_stops(stops: gradients::FillStops) -> gradients::Stops {
    smooth_split_stops_with(stops, photocraft_io::bake_gradient_smooth_opacity, false)
}

fn smooth_split_stops_with(
    (cs, os): gradients::FillStops,
    bake_opacity: impl FnOnce(Vec<(f32, f32)>, &[f32]) -> Vec<(f32, f32)>,
    rgb8_pixels: bool,
) -> gradients::Stops {
    let mids = vec![0.5; cs.len().saturating_sub(1)];
    let bake = if rgb8_pixels { photocraft_io::gradient_bake::bake_rgb8_tool } else { photocraft_io::bake_gradient };
    let colours: gradients::Stops = bake(cs, &mids, 1.0, photocraft_io::GradientMethod::Smooth)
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
fn split_stops(source: Option<gradients::FillStops>, p: &Value, fg: [f32; 4]) -> Result<Option<gradients::FillStops>> {
    let (mut cs, os) = match source {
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
            params: r##"{"points":[[x,y],…] (document px, at least 3; the outline closes back to the first),"path":{…}? (instead of points: fills a vector path as shape.create takes it, its holes left out; goes only with antiAlias, color, layer, target and historyName),"historyName":"Rectangle Tool|Ellipse Tool|Triangle Tool|Polygon Tool|Star Tool|Line Tool|Custom Shape Tool"? (with path),"erase":bool=false (clears the enclosed area),"antiAlias":bool=true,"color":"#rrggbb"=foreground,"opacity":1..100=100,"mode":"normal|multiply|…|behind (fills only transparency)|clear (erases the enclosed area)"="normal","source":"foreground"|"average" (the mean colour inside the outline)="foreground","sampleLayer":"current"|"all"|…="current" (what Average reads),"style":"fill"|"stroke"|"fillStroke"="fill","strokeWidth":1..250=3,"strokeLocation":"inside"|"center"|"outside"="center","strokeColor":"#rrggbb"=the fill colour (Stroke) or background (Fill & Stroke),"feather":0..250 px=0,"newLayer":bool=false (paints a new layer above, made active; not with clear),"layer":id?,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target}"##,
            enabled: crate::cmd::has_paintable,
            run: outline_fill,
            journal: true,
        },
        CommandSpec {
            id: "paint.gradient",
            label: "Gradient",
            menu: &[],
            shortcut: None,
            params: r##"{"from":[x,y],"to":[x,y],"style":"linear|radial|angle|reflected|diamond"="linear","colors":["#rrggbb",…]? (evenly spaced),"gradient":preset name?,"stops":[[t,"#rrggbb"|"foreground"|"background"],…]?,"transparency":[[t,0..100],…]? (default: the current gradient, see gradient.presets.select),"method":"classic|perceptual|linear|smooth|stripes"? (Photoshop's interpolation; stripes: each stop's colour up to the next; omitted: straight stops; in an 8-bit RGB document a gray Smooth or Perceptual ramp of this tool stays neutral, live Gradient Fill layers keep their own bake),"smoothness":0..100=100,"useTransparency":bool=true (false: the opacity stops are ignored, every colour opaque),"reverse":bool=false,"dither":bool=true,"opacity":1..100=100,"mode":"normal|multiply|…|behind (paints only transparency)|clear (erases by the gradient's strength)"="normal","layer":id? (default: the active layer; a layer name also works),"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target,"classic":bool? (the Gradient tool's mode: false = Gradient mode, whose History step on a layer mask and refusals on a hidden or Lock All layer's mask use that mode's texts; true or omitted = Classic mode's step and the generic refusals)}"##,
            enabled: crate::cmd::has_paintable,
            run: gradient,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "paint_bucket_indexed_threshold_tests.rs"]
mod paint_bucket_indexed_threshold_tests;

#[cfg(test)]
#[path = "gradient_transparency_toggle_tests.rs"]
mod gradient_transparency_toggle_tests;

#[cfg(test)]
#[path = "gradient_32bit_modes_tests.rs"]
mod gradient_32bit_modes_tests;

#[cfg(test)]
#[path = "gradient_mask_greyed_modes_tests.rs"]
mod gradient_mask_greyed_modes_tests;

#[cfg(test)]
#[path = "gradient_classic_indexed_tests.rs"]
mod gradient_classic_indexed_tests;

#[cfg(test)]
#[path = "gradient_doc_channel_blend_tests.rs"]
mod gradient_doc_channel_blend_tests;

#[cfg(test)]
mod bucket_no_op_history_tests;

#[cfg(test)]
mod bucket_bitmap_tests;

#[cfg(test)]
mod paint_bucket_all_layers_rule_tests;

#[cfg(test)]
#[path = "gradient_mask_smooth_transparency_tests.rs"]
mod gradient_mask_smooth_transparency_tests;

#[cfg(test)]
#[path = "gradient_mask_gray32_tests.rs"]
mod gradient_mask_gray32_tests;

#[cfg(test)]
mod bucket_behind_tests;

#[cfg(test)]
mod outline_fill_tests;

#[cfg(test)]
#[path = "gradient_opacity_step_tests.rs"]
mod gradient_opacity_step_tests;

#[cfg(test)]
#[path = "gradient_mask_rgb32_tests.rs"]
mod gradient_mask_rgb32_tests;

#[cfg(test)]
#[path = "gradient_classic_bitmap_tests.rs"]
mod gradient_classic_bitmap_tests;

#[cfg(test)]
#[path = "gradient_dissolve_tests.rs"]
mod gradient_dissolve_tests;

#[cfg(test)]
mod gradient_32bit_linear_tests;

#[cfg(test)]
#[path = "gradient_smooth_neutral_tests.rs"]
mod gradient_smooth_neutral_tests;

#[cfg(test)]
mod gradient_clear_mode_tests;

#[cfg(test)]
#[path = "gradient_mask_method_levels_tests.rs"]
mod gradient_mask_method_levels_tests;

#[cfg(test)]
#[path = "gradient_classic_mask_gray_tests.rs"]
mod gradient_classic_mask_gray_tests;

#[cfg(test)]
#[path = "gradient_cmyk_classic_method_tests.rs"]
mod gradient_cmyk_classic_method_tests;

#[cfg(test)]
#[path = "gradient_cmyk_profile_tests.rs"]
mod gradient_cmyk_profile_tests;

#[cfg(test)]
#[path = "gradient_multichannel_ink_tests.rs"]
mod gradient_multichannel_ink_tests;

#[cfg(test)]
#[path = "gradient_mode_gray_doc_mask_tests.rs"]
mod gradient_mode_gray_doc_mask_tests;
