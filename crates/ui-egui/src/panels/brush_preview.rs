//! Brush previews for the Brush Settings and Brushes panels: the S-curve stroke strip and tip
//! thumbnails, rendered with the real brush engine. The signatures below name what a preview
//! depends on; the framework's texture store keys its textures by them, so a preview re-renders
//! only when something that changes it changes.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use craft::draw::ui::brush_settings::PreviewStroke;
use egui::Color32;
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::{self, Control, Pattern, ResponseCurve, StrokePoint, TipShape};

fn js<T: serde::Serialize>(h: &mut DefaultHasher, v: &T) {
    serde_json::to_vec(v).unwrap_or_default().hash(h);
}

/// Size plus a strided sample of a bitmap: imported tips can be millions of pixels.
fn tile_sig(h: &mut DefaultHasher, t: &paint::GrayTile) {
    (t.width, t.height, t.data.len()).hash(h);
    let step = (t.data.len() / 4096).max(1);
    // One write of the whole sample: hashing value by value costs a hasher round per value.
    let sample: Vec<u16> = t.data.iter().step_by(step).copied().collect();
    sample.hash(h);
}

/// A stored tile (#1843) by its key, size and whether its full bitmap is loaded (the preview
/// drawn until then is replaced once it is).
fn stored_sig(h: &mut DefaultHasher, r: &paint::StoredTile) {
    (&r.key, r.width, r.height, r.is_loaded()).hash(h);
}

fn tip_shape_sig(h: &mut DefaultHasher, t: &TipShape) {
    match t {
        TipShape::Round => 0u8.hash(h),
        TipShape::Sampled(g) => tile_sig(h, g),
        TipShape::Stored(r) => stored_sig(h, r),
        // The pictures of a brush show a new tip, so its wear does not count.
        TipShape::Erodible(e) => (1u8, e.shape, e.softness.to_bits()).hash(h),
    }
}

/// Cheap signature of everything that changes a brush's stroke preview.
pub fn preview_sig(b: &BrushSettings) -> u64 {
    let mut h = DefaultHasher::new();
    js(
        &mut h,
        &(b.size, b.hardness, b.spacing, b.spacing_enabled, b.opacity, b.flow, b.pressure_size, b.pressure_opacity, b.erase, b.mode, b.angle, b.roundness),
    );
    js(&mut h, &(b.flip_x, b.flip_y, b.aliased, b.noise, b.wet_edges, b.build_up, b.build_up_rate, b.protect_texture, b.seed));
    js(&mut h, &(&b.shape_dynamics, &b.scattering, &b.color_dynamics, &b.transfer, &b.pose, &b.smoothing));
    tip_shape_sig(&mut h, &b.tip);
    let d = &b.dual_brush;
    js(&mut h, &(d.enabled, d.mode, d.size, d.hardness, d.roundness, d.angle, d.spacing, d.scatter, d.both_axes, d.count, d.flip));
    tip_shape_sig(&mut h, &d.tip);
    let t = &b.texture;
    js(&mut h, &(t.enabled, t.invert, t.scale, t.brightness, t.contrast, t.each_tip, t.mode, t.depth, t.depth_jitter));
    match &t.pattern {
        Pattern::Tile(g) => tile_sig(&mut h, g),
        Pattern::Stored(r) => stored_sig(&mut h, r),
        p => js(&mut h, p),
    }
    h.finish()
}

/// The brush whose stroke the Brush Settings strip shows for `b`. A mouse stroke has no pressure reading and paints
/// at full pressure, so until a pen is there (`pen`) a size set to Pen Pressure is held at its full-pressure value
/// and the stroke keeps an even width (#27465). Everything else, Brush Pose with its own pressure included, still
/// previews with the test stroke's simulated pen. The strip takes both its signature and its picture from this
/// brush, so it is redrawn when a pen appears.
pub(super) fn strip_brush(b: &BrushSettings, pen: bool) -> Cow<'_, BrushSettings> {
    let shape = &b.shape_dynamics;
    let sized = b.pressure_size || (shape.enabled && shape.size.control == Control::PenPressure);
    if pen || !sized || b.pose.enabled {
        return Cow::Borrowed(b);
    }
    let mut even = b.clone();
    let size = &mut even.shape_dynamics.size;
    if b.pressure_size {
        // The options bar's Pressure for Size replaces the section's control, whichever it is.
        even.pressure_size = false;
        size.control = Control::Off;
    } else {
        // A response curve can end below 1: full pressure is its end, not always the whole size.
        let full = size.curve.eval(1.0);
        size.curve = ResponseCurve::new(&[[0.0, full], [1.0, full]]);
    }
    Cow::Owned(even)
}

/// `b` as the Pencil paints it, for its stroke preview: every dab is covered or not, whatever the Hardness. It has no
/// Flow, and its Wet Edges page is greyed, so neither thins the preview (#28356).
pub(super) fn pencil_brush(b: &BrushSettings) -> BrushSettings {
    let mut pencil = b.clone();
    pencil.aliased = true;
    pencil.pencil_rim_hardness = Some(b.hardness);
    pencil.hardness = 1.0;
    pencil.flow = 1.0;
    pencil.transfer.flow = paint::Dynamic::default();
    pencil.wet_edges = false;
    pencil
}

/// Signature of a tip thumbnail's inputs.
pub fn tip_sig(tip: &TipShape, hardness: f32, angle: f32, roundness: f32, flip: (bool, bool)) -> u64 {
    let mut h = DefaultHasher::new();
    tip_shape_sig(&mut h, tip);
    (hardness.to_bits(), angle.to_bits(), roundness.to_bits(), flip).hash(&mut h);
    h.finish()
}

/// Times `points` as a stroke that starts slowly and speeds up: its speed grows with the distance
/// along it, from dabs [`START_GAP`] tip widths apart to [`END_GAP`]. With Spacing
/// off, dabs follow the pointer's speed ([`paint::dynamics::SPEED_SPACING_MS`] apart), so the
/// preview runs from overlapping to separate dabs, as Photoshop's does. Untimed, the engine spaced
/// it by distance: a solid stroke (#9916).
fn accelerate(points: &mut [StrokePoint], size: f64) {
    let mut len = 0.0;
    for w in points.windows(2) {
        if let [q, p] = w {
            len += (p.x - q.x).hypot(p.y - q.y);
        }
    }
    if len <= 0.0 || size <= 0.0 {
        return;
    }
    let interval = paint::dynamics::SPEED_SPACING_MS;
    // A speed in px/ms whose dabs land `gap` tip widths apart.
    let speed = |gap: f64| gap * size / interval;
    let (mut at, mut t) = (0.0, 0.0);
    let mut last: Option<(f64, f64)> = None;
    for p in points.iter_mut() {
        if let Some((x, y)) = last {
            let d = (p.x - x).hypot(p.y - y);
            // The segment's mid-point speed.
            let f = (at + d / 2.0) / len;
            t += d / speed(START_GAP + (END_GAP - START_GAP) * f);
            at += d;
        }
        p.time = t;
        last = Some((p.x, p.y));
    }
}

/// The gaps between the first and last dabs of the Spacing-off preview, in tip widths.
const START_GAP: f64 = 0.1;
const END_GAP: f64 = 2.5;

/// A stroke rendered with the brush (scaled down to fit), as straight RGBA8: the framework's
/// [`PreviewStroke`] (Photoshop's S-curve with the pressure tapering in and out).
pub fn preview_pixels(b: &BrushSettings, w: u32, h: u32, color: [f32; 4]) -> Vec<u8> {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let shape = PreviewStroke::new(w, h);
    let mut brush = b.clone();
    if let Some(tip) = b.tip.erodible() {
        brush.tip = TipShape::Erodible(tip.sharpened()).into();
    }
    let k = shape.fit(f64::from(brush.size)) as f32;
    brush.size = (brush.size * k).max(1.0);
    brush.dual_brush.size = (brush.dual_brush.size * k).max(1.0);
    brush.color = color;
    brush.erase = false;
    brush.seed = 7;
    // Build-up adds dabs over (simulated) time: the preview has none.
    brush.build_up = false;
    let mut points: Vec<StrokePoint> = shape.samples().into_iter().map(|s| StrokePoint::new(s.x, s.y, s.pressure)).collect();
    if !brush.spacing_enabled {
        // Smoothed here rather than in the stroke, so the timing follows the path the dabs take:
        // the smoother moves points and can give several the same time.
        if brush.smoothing.enabled && brush.smoothing.amount > 0.0 {
            points = paint::dynamics::smooth_points(&brush.smoothing, 1.0, &points);
            brush.smoothing.enabled = false;
        }
        accelerate(&mut points, f64::from(brush.size));
    }
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut s = photocraft_raster::Surface::new(fmt);
    paint::apply_stroke(&mut s, &paint::Stroke { brush, points }, None, false);
    let r = photocraft_geom::Rect::new(0, 0, w as i32, h as i32);
    let mut px = vec![[0.0f32; 4]; (w * h) as usize];
    s.read_rgba_into(r, &mut px);
    px.iter().flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

/// The stroke preview of `b` in `color` as the picture the framework's `StripImage` takes.
pub fn stroke_image(b: &BrushSettings, [w, h]: [usize; 2], color: Color32) -> egui::ColorImage {
    let c = color.to_normalized_gamma_f32();
    egui::ColorImage::from_rgba_unmultiplied([w, h], &preview_pixels(b, w as u32, h as u32, [c[0], c[1], c[2], 1.0]))
}

/// Box-downsample a tip bitmap so its larger side is at most `max` (cheap bilinear lookups after).
fn shrink(g: &paint::GrayTile, max: u32) -> (u32, u32, Vec<f32>) {
    let (w, h) = (g.width.max(1), g.height.max(1));
    if !g.is_valid() {
        return (1, 1, vec![0.0]);
    }
    let f = (w.max(h) as f32 / max.max(1) as f32).max(1.0);
    let (nw, nh) = (((w as f32 / f).ceil() as u32).max(1), ((h as f32 / f).ceil() as u32).max(1));
    let mut sum = vec![0.0f32; (nw * nh) as usize];
    let mut cnt = vec![0u32; (nw * nh) as usize];
    for y in 0..h {
        let ny = ((y as f32 / f) as u32).min(nh - 1);
        for x in 0..w {
            let nx = ((x as f32 / f) as u32).min(nw - 1);
            let i = (ny * nw + nx) as usize;
            sum[i] += f32::from(g.data[(y * w + x) as usize]) / 65535.0;
            cnt[i] += 1;
        }
    }
    (nw, nh, sum.iter().zip(&cnt).map(|(s, c)| if *c > 0 { s / *c as f32 } else { 0.0 }).collect())
}

/// Coverage (0..1) of a brush tip drawn into an `n × n` cell, with the tip's angle, roundness,
/// flips and (for computed tips) hardness: the Brush Tip Shape grid and Brushes panel thumbnails.
pub fn tip_alpha(tip: &TipShape, hardness: f32, angle: f32, roundness: f32, flip: (bool, bool), n: u32) -> Vec<f32> {
    cell_alpha(tip, (hardness, angle, roundness), flip, n, false)
}

/// [`tip_alpha`]. With `keep_thin` a sampled tip stays thick enough to show, however thin and flat it is: in a cell of a
/// few pixels it would fall between the samples (#28242).
fn cell_alpha(tip: &TipShape, (hardness, angle, roundness): (f32, f32, f32), flip: (bool, bool), n: u32, keep_thin: bool) -> Vec<f32> {
    let n = n.clamp(2, 512);
    let c = n as f32 / 2.0;
    let r = c - 1.0;
    let (sin, cos) = angle.to_radians().sin_cos();
    let round = roundness.clamp(0.01, 1.0);
    // A stored tip draws from its saved preview unless loaded (#1843).
    // An erodible tip shows its solid seen from above, which has a hard edge.
    let hardness = if tip.erodible().is_some() { 1.0 } else { hardness };
    let sampled = tip.bitmap().map(|g| shrink(g, n * 2));
    let mut out = vec![0.0f32; (n * n) as usize];
    // 2×2 supersampling keeps small thumbnails smooth.
    for y in 0..n {
        for x in 0..n {
            let mut acc = 0.0;
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (dx, dy) = (x as f32 + sx - c, c - (y as f32 + sy));
                // Into tip space: undo the counter-clockwise angle, then the roundness squash.
                let mut u = dx * cos + dy * sin;
                let mut v = (-dx * sin + dy * cos) / round;
                if flip.0 {
                    u = -u;
                }
                if flip.1 {
                    v = -v;
                }
                acc += match &sampled {
                    None => paint::dab_coverage(u.hypot(v), r, hardness),
                    Some((tw, th, data)) => {
                        // The tip's larger side spans the cell diameter.
                        let k = (*tw).max(*th) as f32 / (2.0 * r);
                        // The samples nearest the centre are a quarter pixel off each axis: up to this scale they
                        // still reach a side. `v` is already divided by the roundness.
                        let reach = |side: u32| if keep_thin { (2 * side + 1) as f32 } else { f32::INFINITY };
                        let tx = u * k.min(reach(*tw)) + *tw as f32 / 2.0 - 0.5;
                        let ty = -v * k.min(reach(*th) * round) + *th as f32 / 2.0 - 0.5;
                        bilinear(data, *tw, *th, tx, ty)
                    }
                };
            }
            out[(y * n + x) as usize] = (acc / 4.0).clamp(0.0, 1.0);
        }
    }
    out
}

fn bilinear(data: &[f32], w: u32, h: u32, x: f32, y: f32) -> f32 {
    if !(x > -1.0 && y > -1.0 && x < w as f32 && y < h as f32) {
        return 0.0;
    }
    let at = |xi: i32, yi: i32| -> f32 {
        if xi < 0 || yi < 0 || xi >= w as i32 || yi >= h as i32 { 0.0 } else { data.get((yi as u32 * w + xi as u32) as usize).copied().unwrap_or(0.0) }
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (xi, yi) = (x0 as i32, y0 as i32);
    let top = at(xi, yi) * (1.0 - fx) + at(xi + 1, yi) * fx;
    let bottom = at(xi, yi + 1) * (1.0 - fx) + at(xi + 1, yi + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// A tip thumbnail (`n × n`, `n` clamped as [`tip_alpha`] does; `shape` is hardness, angle,
/// roundness) in `color`, as the picture a framework texture takes. Key the texture by
/// [`tip_sig`] and `n`.
pub fn tip_image(tip: &TipShape, (hardness, angle, roundness): (f32, f32, f32), n: u32, color: Color32) -> egui::ColorImage {
    alpha_image(&tip_alpha(tip, hardness, angle, roundness, (false, false), n), n, color)
}

/// [`tip_image`] for a tip at its real size, which may be a few pixels: a thin sampled tip does not vanish.
pub(crate) fn small_tip_image(tip: &TipShape, shape: (f32, f32, f32), n: u32, color: Color32) -> egui::ColorImage {
    alpha_image(&cell_alpha(tip, shape, (false, false), n, true), n, color)
}

fn alpha_image(alpha: &[f32], n: u32, color: Color32) -> egui::ColorImage {
    let side = n.clamp(2, 512) as usize;
    let px: Vec<u8> = alpha.iter().flat_map(|v| [color.r(), color.g(), color.b(), (v * 255.0).round() as u8]).collect();
    egui::ColorImage::from_rgba_unmultiplied([side, side], &px)
}

/// [`tip_image`] as the Pencil stamps the tip: every pixel is covered or not, and a computed tip is a hard disc whatever
/// its hardness (#28356). `shape` is angle and roundness; the short axis stays at least 2 pixels across, so a thin tip
/// does not fall between the pixels.
pub(super) fn pencil_tip_image(tip: &TipShape, (angle, roundness): (f32, f32), n: u32, color: Color32) -> egui::ColorImage {
    let side = n.clamp(2, 512);
    let radius = (side as f32 / 2.0 - 1.0).max(1.0);
    let covered = tip_alpha(tip, 1.0, angle, roundness.max(1.0 / radius), (false, false), side);
    let pixels = covered.iter().map(|&a| if a >= 0.5 { color } else { Color32::TRANSPARENT }).collect();
    egui::ColorImage::new([side as usize; 2], pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_sig_follows_the_brush_not_its_colour() {
        // Colour and the session's foreground don't matter; the brush's own fields do.
        let base = preview_sig(&BrushSettings::default());
        assert_eq!(base, preview_sig(&BrushSettings { color: [1.0, 0.0, 0.0, 1.0], ..Default::default() }));
        assert_ne!(base, preview_sig(&BrushSettings { texture: paint::Texture { enabled: true, ..Default::default() }, ..Default::default() }));
    }

    /// #9916: with Spacing off the preview runs from overlapping dabs (slow) to separate ones
    /// (fast), as Photoshop's does, instead of the solid stroke of Spacing on; toggling Spacing
    /// re-renders it.
    #[test]
    fn spacing_off_previews_dabs_spreading_with_speed() {
        let (w, h) = (343u32, 100u32);
        let covered = |px: &[u8], cols: std::ops::Range<u32>| {
            let n = cols.len() as f64;
            let hit = cols.filter(|&x| (0..h).any(|y| px[((y * w + x) * 4 + 3) as usize] > 32)).count() as f64;
            hit / n
        };
        let on = BrushSettings { size: 10.0, hardness: 1.0, ..Default::default() };
        let off = BrushSettings { spacing_enabled: false, ..on.clone() };
        assert_ne!(preview_sig(&on), preview_sig(&off));
        let (a, b) = (preview_pixels(&on, w, h, [1.0; 4]), preview_pixels(&off, w, h, [1.0; 4]));
        let (left, right) = (20..90, w - 90..w - 20);
        assert!(covered(&a, left.clone()) > 0.95 && covered(&a, right.clone()) > 0.95, "Spacing on is a solid stroke");
        let slow = covered(&b, left);
        let fast = covered(&b, right);
        assert!(slow > 0.95, "slow start: overlapping dabs ({slow})");
        assert!(fast > 0.1 && fast < 0.6, "fast end: separate dabs ({fast})");
        // Smoothing doesn't undo the spread: the preview is timed after it smooths. Heavy smoothing
        // lags the path short of the strip's end, so its two ends are measured where it lies.
        for amount in [0.5, 0.95] {
            let smoothed = BrushSettings { smoothing: paint::Smoothing { amount, ..Default::default() }, ..off.clone() };
            let px = preview_pixels(&smoothed, w, h, [1.0; 4]);
            let painted: Vec<u32> = (0..w).filter(|&x| (0..h).any(|y| px[((y * w + x) * 4 + 3) as usize] > 32)).collect();
            let (Some(&first), Some(&last)) = (painted.first(), painted.last()) else { panic!("smoothing {amount}: nothing painted") };
            assert!(last - first > 200, "smoothing {amount}: a stroke, not a dot ({first}..{last})");
            let (slow, fast) = (covered(&px, first + 16..first + 86), covered(&px, last - 86..last - 16));
            // Separate dabs: well short of a solid stroke's cover (over 0.95, as Spacing on gives).
            assert!(slow > 0.95 && fast > 0.1 && fast < 0.8, "smoothing {amount}: slow {slow}, fast {fast}");
        }
    }

    #[test]
    fn preview_draws_a_stroke_that_fits() {
        // The preview's S-curve carries a pressure ramp, so the coverage window below is a
        // tapering stroke's: Pressure for Size is off by default since #11809, so the brush asks.
        let mut b = BrushSettings { size: 400.0, pressure_size: true, ..Default::default() };
        let px = preview_pixels(&b, 120, 40, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(px.len(), 120 * 40 * 4);
        let covered = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count();
        assert!(covered > 200 && covered < 120 * 40 / 2, "{covered}");
        // Dynamics change the preview.
        b.scattering.enabled = true;
        b.scattering.scatter.jitter = 3.0;
        assert_ne!(preview_pixels(&b, 120, 40, [1.0, 0.0, 0.0, 1.0]), px);
        // The Brush Settings strip with several sections on stays cheap to re-render.
        b.shape_dynamics.enabled = true;
        b.shape_dynamics.size.jitter = 0.4;
        b.texture.enabled = true;
        b.dual_brush.enabled = true;
        let t0 = std::time::Instant::now();
        preview_pixels(&b, 488, 76, [1.0; 4]);
        eprintln!("strip render: {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);
    }

    #[test]
    fn stored_tips_draw_their_saved_preview_until_loaded() {
        // #1843: library presets keep a small preview, and thumbnails never need the full tip.
        let full = paint::GrayTile::from_fn(900, 300, |x, _| if x < 450 { 1.0 } else { 0.4 });
        let r =
            paint::StoredTile { key: "k".into(), width: 900, height: 300, preview: std::sync::Arc::new(full.preview(paint::tile::PREVIEW_SIDE)), full: None };
        let loaded = paint::StoredTile { full: Some(std::sync::Arc::new(full.clone())), ..r.clone() };
        let n = 36;
        let thumb = |t: &TipShape| tip_alpha(t, 1.0, 0.0, 1.0, (false, false), n);
        let (from_preview, from_full) = (thumb(&TipShape::Stored(r.clone())), thumb(&TipShape::Sampled(full)));
        let worst = from_preview.iter().zip(&from_full).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 0.05, "preview thumbnail differs by {worst}");
        // Loading the tip re-renders the thumbnail; the stroke preview paints with the preview.
        let sig = |t: paint::StoredTile| tip_sig(&TipShape::Stored(t), 1.0, 0.0, 1.0, (false, false));
        assert_ne!(sig(r.clone()), sig(loaded));
        let b = BrushSettings { tip: TipShape::Stored(r).into(), size: 900.0, ..Default::default() };
        let px = preview_pixels(&b, 120, 40, [1.0, 0.0, 0.0, 1.0]);
        assert!(px.as_chunks::<4>().0.iter().any(|p| p[3] > 128));
    }

    #[test]
    fn tip_thumbnails_follow_shape_angle_and_roundness() {
        let n = 32;
        let at = |a: &[f32], x: u32, y: u32| a[(y * n + x) as usize];
        let hard = tip_alpha(&TipShape::Round, 1.0, 0.0, 1.0, (false, false), n);
        assert!(at(&hard, 16, 16) > 0.99 && at(&hard, 0, 0) < 0.01 && at(&hard, 29, 16) > 0.9);
        let soft = tip_alpha(&TipShape::Round, 0.0, 0.0, 1.0, (false, false), n);
        assert!(at(&soft, 26, 16) < at(&hard, 26, 16));
        // 25 % roundness: flat ellipse, wide along x; rotated 90°, tall along y.
        let flat = tip_alpha(&TipShape::Round, 1.0, 0.0, 0.25, (false, false), n);
        assert!(at(&flat, 28, 16) > 0.9 && at(&flat, 16, 4) < 0.01);
        let tall = tip_alpha(&TipShape::Round, 1.0, 90.0, 0.25, (false, false), n);
        assert!(at(&tall, 16, 4) > 0.9 && at(&tall, 28, 16) < 0.01);
        // A sampled tip: a 300×100 bar fills the cell's width, centred.
        let bar = paint::GrayTile::from_fn(300, 100, |_, _| 1.0);
        let s = tip_alpha(&TipShape::Sampled(bar), 1.0, 0.0, 1.0, (false, false), n);
        assert!(at(&s, 3, 16) > 0.9 && at(&s, 16, 2) < 0.01);
        // Degenerate input never panics.
        let empty = paint::GrayTile { width: 0, height: 0, data: vec![].into() };
        assert!(tip_alpha(&TipShape::Sampled(empty), 1.0, 0.0, 0.0, (true, true), 0).iter().all(|v| *v == 0.0));
    }
}
