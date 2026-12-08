//! The Gradient and Paint Bucket in View › 360° View (#15726), over the whole latlong: the gradient's position is
//! measured on the sphere, so it carries on past the view and across the ±180° seam, and the bucket floods the
//! latlong itself, carried across the seam. Both keep to the selection. `paint.projectedTool` runs them.

use photocraft_algo::paint::GradientShape;
use photocraft_algo::selection::Region;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::equirect::ViewProjection;
use crate::{EngineError, Result, Session};

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: [f64; 3], b: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] - k * b[0], a[1] - k * b[1], a[2] - k * b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-12).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

/// The 360° View's Gradient over the whole sphere, measured by angle so it wraps around
/// consistently. The axis is the great circle through the start and end directions; `c` is the
/// unit tangent of that circle at their midpoint, so bands of equal `t` are the small circles
/// `asin(d·c) = const` crossing the axis at right angles (a vertical drag at the horizon gives
/// horizontal bands all the way round). `e` is the across direction (the view's right-hand
/// perpendicular of the drag, for Diamond and Angle).
pub(crate) struct SphereGradient {
    a: [f64; 3],
    c: [f64; 3],
    e: [f64; 3],
    th_a: f64,
    len: f64,
    radial_len: f64,
    shape: GradientShape,
}

impl SphereGradient {
    pub(crate) fn new(vp: &ViewProjection, from: [f64; 2], to: [f64; 2], shape: GradientShape) -> Option<Self> {
        let a = vp.view_to_dir(from[0], from[1]);
        let b = vp.view_to_dir(to[0], to[1]);
        // The axis great circle's normal; `fwd` (the view's forward direction in that circle's
        // plane) is where the bands are centred, so `c` is the circle's tangent there: a drag
        // through the view centre's vertical gives bands that are exactly latitudes.
        let n = norm(cross(a, b))?;
        let f = vp.view_to_dir(vp.w / 2.0, vp.h / 2.0);
        let fwd = norm(sub(f, n, dot(f, n))).or_else(|| norm([a[0] + b[0], a[1] + b[1], a[2] + b[2]]))?;
        // Level bands: where the axis circle crosses the horizon, its tangent is the steepest
        // climb (world up within the circle's plane), so a vertical drag gives latitudes at any
        // view pitch. A drag along the horizon itself centres on the view's forward instead.
        let up = [0.0, 1.0, 0.0];
        let up_in = sub(up, n, dot(up, n));
        let mut c = if dot(up_in, up_in) > 0.04 { norm(up_in)? } else { norm(cross(n, fwd))? };
        if dot(c, sub(b, a, 1.0)) < 0.0 {
            c = [-c[0], -c[1], -c[2]];
        }
        // Bands that can't tell the ends apart (a drag along a level row off the horizon): measure along the drag
        // itself, by the circle's tangent at the midpoint.
        if (dot(b, c) - dot(a, c)).abs() < 1e-6 {
            let mid = norm([a[0] + b[0], a[1] + b[1], a[2] + b[2]])?;
            c = norm(cross(n, mid))?;
            if dot(c, sub(b, a, 1.0)) < 0.0 {
                c = [-c[0], -c[1], -c[2]];
            }
        }
        let (th_a, th_b) = (dot(a, c).clamp(-1.0, 1.0).asin(), dot(b, c).clamp(-1.0, 1.0).asin());
        let len = (th_b - th_a).max(1e-9);
        let radial_len = dot(a, b).clamp(-1.0, 1.0).acos().max(1e-9);
        // Across: the axis circle's normal, signed like the flat tool's (−uy, ux).
        let mut e = n;
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-9);
        let p = vp.view_to_dir(from[0] - dy / l, from[1] + dx / l);
        if dot(sub(p, a, 1.0), e) < 0.0 {
            e = [-e[0], -e[1], -e[2]];
        }
        Some(Self { a, c, e, th_a, len, radial_len, shape })
    }

    pub(crate) fn t(&self, d: [f64; 3]) -> f32 {
        let along = dot(d, self.c).clamp(-1.0, 1.0).asin() - self.th_a;
        let across = dot(d, self.e).clamp(-1.0, 1.0).asin();
        let t = match self.shape {
            GradientShape::Linear => along / self.len,
            GradientShape::Radial => dot(d, self.a).clamp(-1.0, 1.0).acos() / self.radial_len,
            GradientShape::Reflected => along.abs() / self.len,
            GradientShape::Diamond => (along.abs() + across.abs()) / self.len,
            GradientShape::Angle => (across.atan2(along) / std::f64::consts::TAU).rem_euclid(1.0),
        };
        t.clamp(0.0, 1.0) as f32
    }
}

/// How many colours [`GradientLook::colors`] holds: the stops sampled evenly from 0 to 1.
pub const LOOK_COLORS: usize = 64;

/// The 360° View's Gradient as the screen can draw it while it is dragged, on the graphics card: the sphere axes
/// [`SphereGradient`] measures by, and the gradient's colours sampled evenly, reversed and with the tool's opacity
/// in their alpha. Only for a drag the card shows exactly as the release paints it ([`gradient_look`]).
pub struct GradientLook {
    /// The start direction and the start angle, the tangent along the gradient and its length in radians, and the
    /// across direction and the Radial shape's length.
    pub axes: [[f32; 4]; 3],
    /// 0 Linear, 1 Radial, 2 Angle, 3 Reflected, 4 Diamond.
    pub shape: u32,
    /// Straight RGBA document colours, [`LOOK_COLORS`] of them from the gradient's start to its end.
    pub colors: Vec<[f32; 4]>,
}

/// The 360° View Gradient dragged from view `from` to `to` (`params` as `paint.gradient` takes them, in a view of
/// projection `vp`), when the screen can show it exactly over the composite: an 8- or 16-bit RGB or Grayscale
/// document, with no selection, painting the active layer's pixels in Normal mode, the layer's transparency unlocked
/// or the layer the opaque background, and the layer (with its groups) joining the picture plainly: Normal, full
/// opacity, no mask, effects or clipping.
/// `None` otherwise: the view then shows the CPU preview.
pub fn gradient_look(s: &Session, params: &Value, vp: &ViewProjection, from: [f64; 2], to: [f64; 2]) -> Option<GradientLook> {
    use photocraft_color::{BlendMode, ColorMode, SampleType};
    let st = s.active()?;
    let doc = &st.doc;
    let id = st.active_layer?;
    let format = doc.pixel_format();
    let plain = matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && format.sample != SampleType::F32;
    let pixels = crate::channel_cmds::target_of(params) == crate::channel_cmds::Target::Pixels;
    // A locked layer keeps its transparency: drawn over the document the same only on the opaque background.
    let locked = doc.effective_locks(id).transparency && !doc.is_background(id);
    if !plain || !pixels || doc.selection.is_some() || locked || doc.layer(id)?.surface().is_none() {
        return None;
    }
    // The card draws it over the whole picture: a visible layer above would hide what the release paints.
    let walk = doc.walk();
    let at = walk.iter().position(|(_, _, l)| l.id == id)?;
    if walk[at + 1..].iter().any(|(_, _, l)| l.visible) || !effectively_visible(&walk, at) || !composites_plainly(&walk, at) {
        return None;
    }
    let g = crate::paint_cmds::gradient_setup(s, params).ok()?;
    if g.blend != BlendMode::Normal {
        return None;
    }
    // Two stops closer than one step of the lookup can fall between its samples, and the preview would blur a hard
    // edge or miss a narrow band that the release draws: the CPU preview shows those exactly.
    if g.stops.windows(2).any(|w| w[1].0 - w[0].0 < 1.0 / (LOOK_COLORS - 1) as f32) {
        return None;
    }
    let sg = SphereGradient::new(vp, from, to, g.shape)?;
    let f = |v: [f64; 3], w: f64| [v[0] as f32, v[1] as f32, v[2] as f32, w as f32];
    let shape = match g.shape {
        GradientShape::Linear => 0,
        GradientShape::Radial => 1,
        GradientShape::Angle => 2,
        GradientShape::Reflected => 3,
        GradientShape::Diamond => 4,
    };
    let colors = (0..LOOK_COLORS)
        .map(|i| {
            let t = i as f32 / (LOOK_COLORS - 1) as f32;
            let mut c = photocraft_algo::paint::sample_stops(&g.stops, if g.reverse { 1.0 - t } else { t });
            c[3] *= g.opacity;
            c
        })
        .collect();
    Some(GradientLook { axes: [f(sg.a, sg.th_a), f(sg.c, sg.len), f(sg.e, sg.radial_len)], shape, colors })
}

/// Whether the layer at `at` in a pre-order `walk`, and every group around it, composites into the picture as itself:
/// Normal, full opacity, no mask, effects, clipping or blending ranges. The card draws the gradient over the
/// composite; a layer that changes how its pixels join it would show a different picture at the release.
fn composites_plainly(walk: &[(photocraft_doc::LayerPath, usize, &photocraft_doc::Layer)], at: usize) -> bool {
    use photocraft_color::BlendMode;
    let plain = |l: &photocraft_doc::Layer, group: bool| {
        (l.blend == BlendMode::Normal || (group && l.blend == BlendMode::PassThrough))
            && l.opacity >= 1.0
            && l.fill_opacity >= 1.0
            && !l.clipped
            && l.mask.is_none()
            && l.vector_mask.is_none()
            && l.effects.items.is_empty()
            && l.blend_if.ranges.is_empty()
    };
    if !plain(walk[at].2, false) {
        return false;
    }
    let mut depth = walk[at].1;
    for (_, d, l) in walk[..at].iter().rev() {
        if *d < depth {
            if !plain(l, true) {
                return false;
            }
            depth = *d;
        }
    }
    true
}

/// Whether the layer at `at` in a pre-order `walk` and every group around it are shown: a hidden target paints
/// nothing the picture would show, so a gradient drawn over the composite would be wrong.
fn effectively_visible(walk: &[(photocraft_doc::LayerPath, usize, &photocraft_doc::Layer)], at: usize) -> bool {
    let mut depth = walk[at].1;
    if !walk[at].2.visible {
        return false;
    }
    for (_, d, l) in walk[..at].iter().rev() {
        if *d < depth {
            if !l.visible {
                return false;
            }
            depth = *d;
        }
    }
    true
}

fn bad(msg: &str) -> EngineError {
    EngineError::BadParams { cmd: "paint.projectedTool".into(), msg: msg.into() }
}

/// Gradient from view `from` to `to` over the whole document (the selection's bounds if any).
pub(crate) fn gradient(s: &mut Session, params: &Value, vp: &ViewProjection, from: [f64; 2], to: [f64; 2]) -> Result<Rect> {
    let g = crate::paint_cmds::gradient_setup(s, params)?;
    let sg = SphereGradient::new(vp, from, to, g.shape).ok_or_else(|| bad("the gradient needs two different points"))?;
    s.edit("Gradient", |doc, active| {
        let (iw, ih) = (doc.size.width as f64, doc.size.height as f64);
        let sel = doc.selection.clone();
        let area = sel.as_ref().map(|m| m.content_bounds()).filter(|r| !r.is_empty()).unwrap_or_else(|| doc.bounds()).intersect(&doc.bounds());
        // Per-column/row trig tables: one sin/cos pair per column and row, not per pixel.
        let cols: Vec<(f64, f64)> = (0..doc.size.width).map(|x| ((x as f64 + 0.5) / iw - 0.5) * std::f64::consts::TAU).map(|l| l.sin_cos()).collect();
        let rows: Vec<(f64, f64)> = (0..doc.size.height).map(|y| ((0.5 - (y as f64 + 0.5) / ih) * std::f64::consts::PI).sin_cos()).collect();
        let t_at = |x: i32, y: i32| {
            let (sl, cl) = rows[y.clamp(0, rows.len() as i32 - 1) as usize];
            let (so, co) = cols[x.clamp(0, cols.len() as i32 - 1) as usize];
            sg.t([cl * so, sl, cl * co])
        };
        let (surf, lock) = crate::channel_cmds::target_surface(doc, *active, params)?;
        photocraft_algo::paint::paint_gradient_by(surf, area, t_at, &g.fill(sel.as_ref(), lock));
        Ok(area)
    })
}

/// The Gradient's live preview on the view-sized scratch: the same sphere formula through each
/// view pixel's direction, so the preview is the committed result.
pub(crate) fn gradient_view(s: &mut Session, params: &Value, vp: &ViewProjection, from: [f64; 2], to: [f64; 2]) -> Result<()> {
    let g = crate::paint_cmds::gradient_setup(s, params)?;
    let Some(sg) = SphereGradient::new(vp, from, to, g.shape) else { return Ok(()) };
    let vp = *vp;
    s.edit("Gradient", |doc, active| {
        let sel = doc.selection.clone();
        let area = sel.as_ref().map(|m| m.content_bounds()).filter(|r| !r.is_empty()).unwrap_or_else(|| doc.bounds()).intersect(&doc.bounds());
        let t_at = |x: i32, y: i32| sg.t(vp.view_to_dir(f64::from(x) + 0.5, f64::from(y) + 0.5));
        let (surf, lock) = crate::channel_cmds::target_surface(doc, *active, params)?;
        photocraft_algo::paint::paint_gradient_by(surf, area, t_at, &g.fill(sel.as_ref(), lock));
        Ok(())
    })
}

/// Paint Bucket at latlong pixel `seed`, flooding across the ±180° seam. A pattern fill is the flat Paint Bucket at
/// the seed, without the carry.
pub(crate) fn bucket(s: &mut Session, params: &Value, seed: (i32, i32)) -> Result<Rect> {
    let b = crate::paint_cmds::bucket_setup(s, params)?;
    if b.pattern || s.active().is_some_and(|d| d.doc.mode == photocraft_color::ColorMode::Bitmap) {
        let mut p = params.clone();
        p["x"] = json!(seed.0);
        p["y"] = json!(seed.1);
        s.execute("paint.bucket", p)?;
        return Ok(s.active().map(|d| d.doc.bounds()).unwrap_or(Rect::EMPTY));
    }
    // A click on a pixel the selection leaves out fills nothing, as on the flat canvas.
    if s.active().is_some_and(|d| d.doc.selection.as_ref().is_some_and(|m| m.sample_channel(seed.0, seed.1, 0) <= 0.0)) {
        return Ok(Rect::EMPTY);
    }
    let inks = s.tools.picked_cmyk([b.color[0], b.color[1], b.color[2]]).filter(|_| b.color[3] >= 1.0);
    let sampled = if b.all { Some(crate::selection_cmds::sample_rgba8(s, true)?) } else { None };
    let layer = s.active().and_then(|st| st.active_layer);
    s.edit("Paint Bucket", |doc, _| {
        let area = doc.bounds();
        let sel = doc.selection.clone();
        let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, params)?;
        let (rarea, mut img) = match sampled {
            Some((a, img)) => (a, img),
            None => (area, photocraft_algo::selection::rgba8_image(surf, area)),
        };
        let Some(region) = seam_region(&mut img, rarea, seed, b.tolerance, b.contiguous, b.anti_alias) else { return Ok(Rect::EMPTY) };
        let bbox = region.bbox;
        photocraft_algo::paint::bucket_fill_region_inks(surf, &region, b.opacity, sel.as_ref(), lock, |_, _| b.color, inks, b.mode);
        surf.prune();
        Ok(bbox)
    })
}

/// The wand region from `seed`, continued across the left/right edges (the ±180° seam): a
/// pixel on one edge next to a filled pixel on the other, similar to the seed colour, seeds
/// another flood (compared against the original seed colour). `img` is modified in place.
pub(crate) fn seam_region(img: &mut [[u8; 4]], area: Rect, seed: (i32, i32), tol: f32, contiguous: bool, aa: bool) -> Option<Region> {
    let first = photocraft_algo::selection::wand_region(img, area, seed, tol, contiguous, aa)?;
    if !contiguous || area.width() < 2 {
        return Some(first);
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let target = img[(seed.1 - area.y0) as usize * w + (seed.0 - area.x0) as usize];
    let t = (tol + 1e-3).floor().max(0.0) as i32;
    let similar = |p: [u8; 4]| (target[3] == 0 && p[3] == 0) || (0..4).all(|c| (p[c] as i32 - target[c] as i32).abs() <= t);
    // The union, full-size, built only once a second flood is needed.
    let mut union: Option<Vec<u8>> = None;
    let mut regions = vec![first];
    // A pixel is reached when a region covers it and it matches the seed itself: the soft edge a region has with
    // anti-aliasing on is not a path across the seam.
    let reached = |img: &[[u8; 4]], regions: &[Region], union: &Option<Vec<u8>>, x: i32, y: i32| -> bool {
        let at = (y - area.y0) as usize * w + (x - area.x0) as usize;
        let inside = match union {
            Some(u) => u[at] > 0,
            None => regions.iter().any(|r| r.at(x, y) > 0.0),
        };
        inside && similar(img[at])
    };
    let (xl, xr) = (area.x0, area.x1 - 1);
    // Rows still to look at. A row is looked at again only when a new region reaches one of its edge pixels, so
    // every row is scanned about once however many pockets there are.
    let mut rows: Vec<i32> = (area.y0..area.y1).rev().collect();
    while let Some(y) = rows.pop() {
        for (from, to) in [(xl, xr), (xr, xl)] {
            if !(reached(img, &regions, &union, from, y)
                && !reached(img, &regions, &union, to, y)
                && similar(img[(y - area.y0) as usize * w + (to - area.x0) as usize]))
            {
                continue;
            }
            let i = (y - area.y0) as usize * w + (to - area.x0) as usize;
            let keep = img[i];
            img[i] = target;
            let r = photocraft_algo::selection::wand_region(img, area, (to, y), tol, contiguous, aa);
            img[i] = keep;
            let Some(r) = r else { continue };
            let u = union.get_or_insert_with(|| {
                let mut u = vec![0u8; w * h];
                merge(&mut u, area, &regions[0]);
                u
            });
            merge(u, area, &r);
            if r.bbox.x0 == xl || r.bbox.x1 - 1 == xr {
                rows.extend((r.bbox.y0..r.bbox.y1).filter(|&ry| r.at(xl, ry) > 0.0 || r.at(xr, ry) > 0.0));
            }
            // The union holds the pixels now: only the box is kept, so many pockets don't each keep a mask.
            regions[0].mask = Vec::new();
            regions.push(Region { bbox: r.bbox, mask: Vec::new() });
        }
    }
    match union {
        None => regions.pop(),
        Some(mask) => {
            let bbox = regions.iter().fold(Rect::EMPTY, |acc, r| if acc.is_empty() { r.bbox } else { acc.union(&r.bbox) });
            let bw = bbox.width() as usize;
            let mut m = vec![0u8; bw * bbox.height() as usize];
            for y in 0..bbox.height() as usize {
                let src = (bbox.y0 - area.y0) as usize + y;
                let s0 = src * w + (bbox.x0 - area.x0) as usize;
                m[y * bw..(y + 1) * bw].copy_from_slice(&mask[s0..s0 + bw]);
            }
            Some(Region { bbox, mask: m })
        }
    }
}

fn merge(u: &mut [u8], area: Rect, r: &Region) {
    let w = area.width() as usize;
    let bw = r.bbox.width() as usize;
    for y in 0..r.bbox.height() as usize {
        let row = ((r.bbox.y0 - area.y0) as usize + y) * w + (r.bbox.x0 - area.x0) as usize;
        for x in 0..bw {
            let v = r.mask[y * bw + x];
            if v > u[row + x] {
                u[row + x] = v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equirect::Camera;

    /// A 2048×1024 F32 latlong, black; a red (selection-free) gradient covers the whole sphere.
    fn f32_doc() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2048, "height": 1024, "depth": 32})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        s
    }

    fn px(s: &Session, x: i32, y: i32) -> Vec<f32> {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
    }

    const SHAPES: [GradientShape; 5] = [GradientShape::Linear, GradientShape::Radial, GradientShape::Reflected, GradientShape::Diamond, GradientShape::Angle];

    #[test]
    fn sphere_gradient_is_close_to_the_flat_preview_near_the_drag() {
        let vp = ViewProjection::new(Camera { yaw: 30.0, pitch: 20.0, fov: 60.0 }, 800.0, 600.0);
        let g = SphereGradient::new(&vp, [400.0, 400.0], [400.0, 200.0], GradientShape::Linear).unwrap();
        for (x, y) in [(400.5, 300.5), (400.5, 380.5), (400.5, 220.5)] {
            let flat = photocraft_algo::paint::tool_gradient_t(GradientShape::Linear, (400.0, 400.0), (400.0, 200.0), x as f32, y as f32);
            let t = g.t(vp.view_to_dir(x, y));
            assert!((t - flat).abs() < 0.03, "({x},{y}): {t} vs flat {flat}");
        }
    }

    /// A vertical drag at yaw 0 from pitch −10° to +10° is level: every latlong row
    /// is constant (the value depends only on latitude), also from a view pitched down 5°.
    /// A drag along a level row above the horizon runs from the start colour to the end colour, not the start colour
    /// at both ends.
    #[test]
    fn a_level_drag_off_the_horizon_runs_end_to_end() {
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 90.0 }, 800.0, 600.0);
        let g = SphereGradient::new(&vp, [300.0, 150.0], [500.0, 150.0], GradientShape::Linear).unwrap();
        let t = |x: f64| g.t(vp.view_to_dir(x, 150.0));
        assert!(t(300.0) < 0.05 && t(500.0) > 0.95 && (0.3..0.7).contains(&t(400.0)), "{} {} {}", t(300.0), t(400.0), t(500.0));
    }

    /// The bucket carries across the seam as many times as it takes: 65 separate pixels on the right edge, each
    /// reached across the seam from the left column.
    #[test]
    fn the_seam_flood_reaches_every_crossing() {
        let (w, h) = (6, 140);
        let area = Rect::new(0, 0, w, h);
        let mut img = vec![[255u8, 255, 255, 255]; (w * h) as usize];
        for y in 0..h {
            img[(y * w) as usize] = [0, 0, 0, 255];
        }
        for k in 0..65 {
            img[(2 * k * w + w - 1) as usize] = [0, 0, 0, 255];
        }
        let r = seam_region(&mut img, area, (0, 0), 0.0, true, false).expect("a region");
        let filled = (0..65).filter(|k| r.at(w - 1, 2 * k) > 0.0).count();
        assert_eq!(filled, 65);
        assert_eq!(r.at(2, 10), 0.0, "the white middle stays out");
    }

    /// The soft edge a region gets with anti-aliasing is not a way across the seam: a pocket on the right edge whose
    /// row has only a black fringe pixel at the left stays out.
    #[test]
    fn a_fringe_pixel_does_not_carry_the_flood_across_the_seam() {
        let (w, h) = (6, 5);
        let area = Rect::new(0, 0, w, h);
        let mut img = vec![[0u8, 0, 0, 255]; (w * h) as usize];
        for y in 0..h {
            for x in 1..w - 2 {
                img[(y * w + x) as usize] = [255, 255, 255, 255];
            }
        }
        img[(2 * w + w - 1) as usize] = [255, 255, 255, 255];
        let r = seam_region(&mut img, area, (1, 0), 0.0, true, true).expect("a region");
        assert!(r.at(1, 0) > 0.0, "the seed's own region is selected");
        assert_eq!(r.at(w - 1, 2), 0.0, "the pocket has no matching path to it");
    }

    /// Many pockets along the seam, one on every other row, are all reached.
    #[test]
    fn the_seam_flood_reaches_pockets_on_alternating_rows() {
        let (w, h) = (6, 400);
        let area = Rect::new(0, 0, w, h);
        let mut img = vec![[0u8, 0, 0, 255]; (w * h) as usize];
        for y in 0..h {
            img[(y * w) as usize] = [255, 255, 255, 255];
        }
        for k in 0..h / 2 {
            img[(2 * k * w + w - 1) as usize] = [255, 255, 255, 255];
        }
        let r = seam_region(&mut img, area, (0, 0), 0.0, true, false).expect("a region");
        assert_eq!((0..h / 2).filter(|k| r.at(w - 1, 2 * k) > 0.0).count(), (h / 2) as usize);
    }

    fn look_session() -> (Session, ViewProjection) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        (s, ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 90.0 }, 160.0, 80.0))
    }

    /// The card draws over the visible composite, so a hidden target layer, which the release paints without any
    /// visible change, gets no GPU gradient.
    #[test]
    fn a_hidden_target_gets_no_gpu_gradient() {
        let (mut s, vp) = look_session();
        assert!(gradient_look(&s, &json!({}), &vp, [50.0, 40.0], [110.0, 40.0]).is_some(), "a visible target gets one");
        let id = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
        assert!(gradient_look(&s, &json!({}), &vp, [50.0, 40.0], [110.0, 40.0]).is_none());
    }

    /// The card draws at full strength over the composite, so a target layer that joins it differently (partly
    /// transparent, a blend mode, a mask) gets the CPU preview, which runs through the layer's settings.
    #[test]
    fn a_target_that_does_not_composite_plainly_gets_no_gpu_gradient() {
        let (mut s, vp) = look_session();
        let id = s.active().unwrap().active_layer.unwrap();
        let ask = |s: &Session| gradient_look(s, &json!({}), &vp, [50.0, 40.0], [110.0, 40.0]).is_some();
        assert!(ask(&s));
        s.edit("opacity", |doc, _| {
            doc.layer_mut(id).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
        assert!(!ask(&s), "half opacity");
        s.edit("opacity", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.opacity = 1.0;
            l.blend = photocraft_color::BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
        assert!(!ask(&s), "Multiply");
        s.edit("mask", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.blend = photocraft_color::BlendMode::Normal;
            l.mask = Some(photocraft_doc::LayerMask::reveal_all());
            Ok(())
        })
        .unwrap();
        assert!(!ask(&s), "a mask");
    }

    /// Stops closer together than a step of the colour lookup are left to the CPU preview, which draws them as the
    /// release does.
    #[test]
    fn stops_closer_than_a_lookup_step_get_no_gpu_gradient() {
        let (s, vp) = look_session();
        let colors = |n: usize| json!({"colors": (0..n).map(|i| if i % 2 == 0 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] }).collect::<Vec<_>>()});
        assert!(gradient_look(&s, &colors(3), &vp, [50.0, 40.0], [110.0, 40.0]).is_some());
        assert!(gradient_look(&s, &colors(80), &vp, [50.0, 40.0], [110.0, 40.0]).is_none());
    }

    #[test]
    fn a_vertical_drag_at_the_horizon_is_level_all_round() {
        for pitch in [0.0, -5.0] {
            let vp = ViewProjection::new(Camera { yaw: 0.0, pitch, fov: 90.0 }, 800.0, 600.0);
            let at = |deg: f64| {
                let r = deg.to_radians();
                vp.dir_to_view([0.0, r.sin(), r.cos()]).unwrap()
            };
            let g = SphereGradient::new(&vp, at(-10.0), at(10.0), GradientShape::Linear).unwrap();
            let mut last = -1.0;
            for v in (0..512).step_by(8) {
                let v = v as f64 + 0.5;
                let t0 = g.t(crate::equirect::equirect_to_dir(0.5, v, 1024.0, 512.0));
                for u in (0..1024).step_by(16) {
                    let t = g.t(crate::equirect::equirect_to_dir(u as f64 + 0.5, v, 1024.0, 512.0));
                    assert!((t - t0).abs() < 1e-4, "pitch {pitch}, row {v}: {t} at u={u} vs {t0}");
                }
                // Brighter going up: decreasing with the row.
                if last >= 0.0 {
                    assert!(t0 <= last + 1e-6);
                }
                last = t0;
            }
            // ±10° are the ends; the horizon is the middle.
            let lat = |deg: f64| g.t([0.7 * deg.to_radians().cos(), deg.to_radians().sin(), -0.71 * deg.to_radians().cos()]);
            assert!(lat(-10.0) < 0.01 && lat(10.0) > 0.99 && (lat(0.0) - 0.5).abs() < 0.01, "{} {} {}", lat(-10.0), lat(0.0), lat(10.0));
        }
    }

    /// The whole latlong has no cliffs: neighbouring pixels differ by little, except at the
    /// Angle gradient's own wrap and the two horizon points where the flat gradient converges.
    #[test]
    fn sphere_gradient_is_continuous_over_the_whole_latlong() {
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 90.0 }, 800.0, 600.0);
        let (w, h) = (1024usize, 512usize);
        for shape in SHAPES {
            let g = SphereGradient::new(&vp, [400.0, 550.0], [400.0, 100.0], shape).unwrap();
            let img: Vec<f32> =
                (0..w * h).map(|i| g.t(crate::equirect::equirect_to_dir((i % w) as f64 + 0.5, (i / w) as f64 + 0.5, w as f64, h as f64))).collect();
            if let Ok(out) = std::env::var("GRADIENT_PGM") {
                let mut bytes = format!("P5 {w} {h} 255\n").into_bytes();
                bytes.extend(img.iter().map(|t| (t * 255.0).round() as u8));
                std::fs::write(format!("{out}-{shape:?}.pgm"), bytes).unwrap();
            }
            let mut big = 0;
            for y in 0..h {
                for x in 0..w {
                    let a = img[y * w + x];
                    for b in [img[y * w + (x + 1) % w], img[(y + 1).min(h - 1) * w + x]] {
                        let mut j = (a - b).abs();
                        if shape == GradientShape::Angle {
                            j = j.min(1.0 - j);
                        }
                        if j > 0.25 {
                            big += 1;
                        }
                    }
                }
            }
            assert!(big < 40, "{shape:?}: {big} jumps over 0.25");
        }
    }

    #[test]
    fn projected_gradient_fills_the_whole_f32_latlong_including_behind() {
        let mut s = f32_doc();
        let view = json!({"yaw": 0.0, "pitch": 0.0, "fov": 90.0, "width": 800, "height": 600});
        let p = json!({"command": "paint.gradient", "params": {"target": "pixels", "colors": ["#ff0000", "#0000ff"]}, "projection": view, "points": [[300, 300, 1.0], [500, 300, 1.0]]});
        s.execute("paint.projectedTool", p).unwrap();
        // Directly behind the camera (the seam column) is painted, finite, and at an end colour.
        for (x, y) in [(0, 512), (2047, 512), (1024, 10), (1024, 1010), (1500, 512)] {
            let c = px(&s, x, y);
            assert!(c.iter().all(|v| v.is_finite()) && c[0] + c[2] > 0.9, "({x},{y}) {c:?}");
        }
    }

    #[test]
    fn projected_gradient_respects_the_selection() {
        let mut s = f32_doc();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 1024})).unwrap();
        let view = json!({"yaw": 0.0, "pitch": 0.0, "fov": 90.0, "width": 800, "height": 600});
        let p = json!({"command": "paint.gradient", "params": {"target": "pixels", "colors": ["#ff0000", "#ff0000"]}, "projection": view, "points": [[300, 300, 1.0], [500, 300, 1.0]]});
        s.execute("paint.projectedTool", p).unwrap();
        assert!(px(&s, 50, 512)[0] > 0.9, "inside the selection (behind the view)");
        assert!(px(&s, 1024, 512)[0] < 0.01, "outside the selection");
    }

    #[test]
    fn projected_bucket_floods_the_whole_latlong_and_across_the_seam() {
        let mut s = f32_doc();
        // A white vertical wall at x = 1000..1010 except the seam is open: the area left of the
        // wall (0..1000) and right of it (1010..2048) connect only through the ±180° seam.
        s.execute("select.rect", json!({"x": 1000, "y": 0, "width": 10, "height": 1024})).unwrap();
        s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        // Click at yaw −90° (u ≈ 512), far from the right half.
        let view = json!({"yaw": -90.0, "pitch": 0.0, "fov": 90.0, "width": 800, "height": 600});
        let p = json!({"command": "paint.bucket", "params": {"target": "pixels", "tolerance": 10, "contiguous": true, "contents": "foreground"}, "projection": view, "points": [[400, 300, 1.0]]});
        s.execute("paint.projectedTool", p).unwrap();
        let fg = px(&s, 512, 512);
        assert!(fg != vec![0.0, 0.0, 0.0, 1.0], "filled at the click: {fg:?}");
        assert_eq!(px(&s, 1500, 512), fg, "the right half filled across the seam");
        assert_eq!(px(&s, 1005, 512), vec![1.0, 1.0, 1.0, 1.0], "the wall is not filled");
    }
}
