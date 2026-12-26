//! Brush tip outlines for the painting cursor: closed rings in units of the brush radius
//! (1 = size / 2), screen-oriented (x right, y down), ready for the UI to scale by the radius.
//! The Pencil's aliased dab is whole pixels instead: [`aliased_outline`] traces them, in pixels.

use std::collections::HashMap;

use photocraft_color::PixelFormat;
use photocraft_geom::{Point, Rect};

use crate::brush::{BrushSettings, TipShape};
use crate::render::BrushContext;
use crate::tile::GrayTile;

/// Segments in the outline of a computed round tip.
const ELLIPSE_SEGMENTS: usize = 64;
/// Budget for all traced ring vertices; the smallest rings are dropped first.
const MAX_POINTS: usize = 512;
/// A traced ring smaller than this many bitmap pixels squared is noise.
const MIN_AREA: f32 = 0.9;
/// "Full size" outlines everything above 1/255; the normal cursor outlines the 50 % contour.
const FULL_THRESHOLD: f32 = 1.0 / 255.0;
const HALF_THRESHOLD: f32 = 0.5;
/// The largest tip, in pixels, [`aliased_outline`] traces. Past it the smooth outline is within a pixel
/// of the stair-steps, and tracing would take longer than a frame.
const MAX_ALIASED_SIZE: f32 = 500.0;
/// The most corners an aliased outline may have; a more ragged sampled tip gets none.
const MAX_ALIASED_CORNERS: usize = 1 << 14;
/// Pixel-edge directions, clockwise on screen (y down): east, south, west, north. A right turn
/// is the next one.
const DIRS: [[i64; 2]; 4] = [[1, 0], [0, 1], [-1, 0], [0, -1]];
/// The sharpest corner a traced ring keeps. The cursor strokes its rings with mitred joins, whose
/// spike grows as 1 / sin(angle / 2): a hair-thin strand of a tip, simplified to a needle, would
/// shoot a line across the canvas (#23897). At 20° a corner's miter stays under 6 line widths.
const MIN_CORNER_DEGREES: f32 = 20.0;

/// The tip outline as closed rings, or `None` when the tip has no usable shape. `full` outlines
/// the whole tip; otherwise the 50 % contour (the Photoshop normal brush tip cursor).
pub fn tip_outline(b: &BrushSettings, full: bool) -> Option<Vec<Vec<[f32; 2]>>> {
    if !b.size.is_finite() || b.size <= 0.0 || !b.angle.is_finite() || !b.roundness.is_finite() {
        return None;
    }
    let ro = effective_roundness(b);
    let (sn, cs) = b.angle.to_radians().sin_cos();
    let (fx, fy) = (if b.flip_x { -1.0 } else { 1.0 }, if b.flip_y { -1.0 } else { 1.0 });
    match &*b.tip {
        TipShape::Round => {
            // The normal cursor is the 50 % contour, matching the plain-circle path (#2744):
            // the soft tip falls off as (1 - t²)⁴, not the old smoothstep midpoint.
            let f = if full { 1.0 } else { crate::half_coverage_radius(1.0, b.hardness) };
            let ring = (0..ELLIPSE_SEGMENTS)
                .map(|i| {
                    let t = std::f32::consts::TAU * i as f32 / ELLIPSE_SEGMENTS as f32;
                    // Tip-local (y up), rotated CCW by the angle, then flipped to screen y down.
                    let (lx, ly) = (t.cos() * f, t.sin() * f * ro);
                    [lx * cs - ly * sn, -(lx * sn + ly * cs)]
                })
                .collect();
            Some(vec![ring])
        }
        TipShape::Bristle(t) => {
            // The normal cursor is the brush head: as wide as the Size across the stroke at Angle 0, thinner along it for
            // a flat one. The full outline takes in everything the bristles cover (their dots, the spread of a fan and the
            // slant of an angle), which depends on the size.
            let ring = if full {
                // Tip-local like the traced prints: across the stroke grows downward in the print, upward here.
                t.footprint(b.size).into_iter().map(|[along, across]| rotate(along, -across, sn, cs)).collect()
            } else {
                let depth = t.shape.depth();
                (0..ELLIPSE_SEGMENTS)
                    .map(|i| {
                        let t = std::f32::consts::TAU * i as f32 / ELLIPSE_SEGMENTS as f32;
                        rotate(t.cos() * depth, t.sin(), sn, cs)
                    })
                    .collect::<Vec<_>>()
            };
            (ring.len() >= 3).then(|| vec![ring])
        }
        TipShape::Sampled(_) | TipShape::Stored(_) => {
            let t = b.tip.bitmap()?;
            if !t.is_valid() {
                return None;
            }
            trace(t, if full { FULL_THRESHOLD } else { HALF_THRESHOLD }, (sn, cs, fx, fy, ro))
        }
    }
}

/// A tip-local point (y up) turned CCW by the angle, as a screen point (y down).
fn rotate(lx: f32, ly: f32, sn: f32, cs: f32) -> [f32; 2] {
    [lx * cs - ly * sn, -(lx * sn + ly * cs)]
}

/// The whole pixels one aliased (Pencil) dab of `b` fills in a target of `format`, for its cursor
/// (#5262, #27044): closed rings of pixel corners in pixels (x right, y down) around a dab centred at
/// the origin. Each ring keeps the filled pixels on its right, so an outer ring runs clockwise on
/// screen and a hole counter-clockwise; where two filled pixels touch only at a corner, each ring turns
/// there to stay on its own pixel. A click at (x, y), snapped to `grid_center(x, y, b.size)` as the
/// Pencil's is, fills the same pixels moved by `grid_center(x, y, b.size) - grid_center(0, 0, b.size)`.
///
/// The rings come from the renderer's own rasterisation, so they are what a click at full pressure
/// paints: tip, size, roundness, angle, flips and the measured rims. What changes from dab to dab (Shape
/// Dynamics, Scattering, Texture, the Dual Brush) is left out: the cursor shows the plain tip. `None`
/// when the tip fills nothing, or is too big or too ragged to outline.
pub fn aliased_outline(b: &BrushSettings, format: Option<PixelFormat>) -> Option<Vec<Vec<[i32; 2]>>> {
    if b.size > MAX_ALIASED_SIZE {
        return None;
    }
    let mut b = b.bounded_for_render();
    // As the Pencil prepares its brush: hard, with the tip's own hardness left to pick the rim.
    b.aliased = true;
    b.pencil_rim_hardness.get_or_insert(b.hardness);
    b.hardness = 1.0;
    b.pressure_size = false;
    b.shape_dynamics.enabled = false;
    b.texture.enabled = false;
    b.dual_brush.enabled = false;
    b.wet_edges = false;
    b.noise = false;
    // On the grid, where a click at the origin lands: a square tip's block hangs on the dab's own point.
    let (x, y) = crate::grid_center(0.0, 0.0, b.size);
    // A bristle tip's print spans its reach in brush sizes, and a dab's radius is scaled by it (`DabBuilder::touch_down`).
    let radius = (b.size / 2.0).max(0.5) * b.tip.reach();
    let mut dab = crate::Dab::round(Point::new(f64::from(x), f64::from(y)), radius, 1.0);
    dab.angle = b.angle.to_radians();
    dab.roundness = b.roundness.clamp(0.01, 1.0);
    dab.flip_x = b.flip_x;
    dab.flip_y = b.flip_y;
    let ctx = BrushContext::new(&b).for_format(format);
    let rect = ctx.dab_rect(&dab, false);
    let mut cov = Vec::new();
    ctx.rasterize(&dab, false, rect, &mut cov);
    pixel_rings(&cov, rect)
}

/// The boundary of the pixels of `rect` that `cov` (row-major) covers, as the rings
/// [`aliased_outline`] describes: one corner per turn, so collinear edges make one side.
fn pixel_rings(cov: &[f32], rect: Rect) -> Option<Vec<Vec<[i32; 2]>>> {
    let (w, h) = (i64::from(rect.width()), i64::from(rect.height()));
    let filled =
        |x: i64, y: i64| (0..w).contains(&x) && (0..h).contains(&y) && usize::try_from(y * w + x).ok().and_then(|i| cov.get(i)).is_some_and(|c| *c > 0.0);
    // The edges leaving each corner ((w + 1) × (h + 1) of them, row-major): bit k heads DIRS[k].
    let corner = |x: i64, y: i64| usize::try_from(y * (w + 1) + x).ok();
    let mut ways = vec![0u8; corner(w, h)? + 1];
    let mut edges = 0usize;
    for y in 0..h {
        for x in 0..w {
            if !filled(x, y) {
                continue;
            }
            // Each side facing an empty pixel, run with this pixel on its right: the top heads
            // east from the top-left corner, the right side south, the bottom west, the left north.
            for (k, (nx, ny), (cx, cy)) in [(0, (x, y - 1), (x, y)), (1, (x + 1, y), (x + 1, y)), (2, (x, y + 1), (x + 1, y + 1)), (3, (x - 1, y), (x, y + 1))]
            {
                if !filled(nx, ny)
                    && let Some(c) = corner(cx, cy).and_then(|i| ways.get_mut(i))
                {
                    *c |= 1u8 << k;
                    edges += 1;
                }
            }
        }
    }
    let mut used = vec![0u8; ways.len()];
    let (mut rings, mut corners) = (Vec::new(), 0usize);
    for (sx, sy) in (0..=h).flat_map(|y| (0..=w).map(move |x| (x, y))) {
        let start = corner(sx, sy)?;
        for k0 in 0..4usize {
            if ways.get(start).is_none_or(|b| b & (1 << k0) == 0) || used.get(start).is_some_and(|b| b & (1 << k0) != 0) {
                continue;
            }
            // Follow the edges until back on this one; each step takes one, so `edges` bounds
            // the walk. A corner has one way on, or two where filled pixels touch diagonally:
            // there the right turn stays on the pixel this ring follows.
            let (mut x, mut y, mut k) = (sx, sy, k0);
            let (mut ring, mut closed) = (Vec::new(), false);
            for _ in 0..edges {
                *used.get_mut(corner(x, y)?)? |= 1 << k;
                let [dx, dy] = *DIRS.get(k)?;
                (x, y) = (x + dx, y + dy);
                let here = *ways.get(corner(x, y)?)?;
                let next = if here.count_ones() == 1 { here.trailing_zeros() as usize } else { (k + 1) % 4 };
                if here & (1 << next) == 0 {
                    return None;
                }
                if next != k {
                    ring.push([i32::try_from(i64::from(rect.x0) + x).ok()?, i32::try_from(i64::from(rect.y0) + y).ok()?]);
                }
                k = next;
                if (x, y, k) == (sx, sy, k0) {
                    closed = true;
                    break;
                }
            }
            corners += ring.len();
            if !closed || corners > MAX_ALIASED_CORNERS {
                return None;
            }
            rings.push(ring);
        }
    }
    (!rings.is_empty()).then_some(rings)
}

/// The roundness a tip is drawn with: its short axis stays at least a pixel, so it grows as the
/// brush shrinks. The cursor cache keys on this, not on the raw setting.
pub fn effective_roundness(b: &BrushSettings) -> f32 {
    b.roundness.clamp(0.0, 1.0).max(0.5 / (b.size / 2.0)).min(1.0)
}

/// The brush size when it is a fraction of a pixel off a whole one and below the bitmap's side:
/// such a tip can be painted at another size than the setting ([`sampled_cursor_size`]). A 1x1
/// bitmap has no reduced levels, so it is painted at the size as set.
pub fn fractional_reduced_size(b: &BrushSettings) -> Option<f32> {
    let t = b.tip.bitmap().filter(|t| t.is_valid())?;
    let side = t.width.max(t.height);
    (side > 1 && b.size.is_finite() && b.size > 0.0 && b.size.fract() != 0.0 && b.size < side as f32).then_some(b.size)
}

/// The bitmap whose cursor may need a correction: an even axis is already aligned, but each odd
/// axis needs its own half-pixel shift (#19337), and a fractional reduced size its whole-pixel
/// diameter (#19087). The cursor cache uses this same check before looking up the paint target.
pub fn sampled_cursor_source(b: &BrushSettings) -> Option<&GrayTile> {
    let odd = |t: &&GrayTile| !t.width.is_multiple_of(2) || !t.height.is_multiple_of(2);
    b.tip.bitmap().filter(|t| t.is_valid() && (odd(t) || fractional_reduced_size(b).is_some()))
}

/// The cursor's bitmap when the stroke renderer paints it with the measured mapping: only static
/// binary tips on U8/U16 paint paths, at any size. The caller caches what it derives from this; a
/// cache miss can classify the source once, but never prepares a full mip pyramid merely to
/// display a cursor.
fn measured_cursor_source(b: &BrushSettings, format: Option<photocraft_color::PixelFormat>) -> Option<&GrayTile> {
    let t = sampled_cursor_source(b)?;
    if !b.size.is_finite() || b.size <= 0.0 {
        return None;
    }
    let pixel_hotspot = format.is_some_and(|f| matches!(f.sample, photocraft_color::SampleType::U8 | photocraft_color::SampleType::U16));
    if !pixel_hotspot {
        return None;
    }
    let bounded = b.bounded_for_render();
    let mut d = crate::Dab::round(photocraft_geom::Point::new(0.0, 0.0), bounded.size / 2.0, 1.0);
    d.angle = bounded.angle.to_radians();
    d.roundness = bounded.roundness.clamp(0.01, 1.0);
    d.flip_x = bounded.flip_x;
    d.flip_y = bounded.flip_y;
    // Check inexpensive eligibility before classifying source pixels. This preserves the other
    // paths without a scan, and reuses an existing mip classification when one is already cached.
    if !crate::render::sampled_dab_measured(&bounded, true, &d, false, pixel_hotspot) {
        return None;
    }
    let binary = crate::mip_cache::cached_tip_binary(t).unwrap_or_else(|| t.data.iter().all(|value| *value == 0 || *value == u16::MAX));
    binary.then_some(t)
}

/// The diameter the cursor shows: the brush size, or the whole-pixel size a reduced tip is painted
/// at where the renderer rounds it (#19087).
pub fn sampled_cursor_size(b: &BrushSettings, format: Option<photocraft_color::PixelFormat>) -> f32 {
    match fractional_reduced_size(b) {
        Some(size) if measured_cursor_source(b, format).is_some() => crate::reduced_tip::whole_size(size),
        _ => b.size,
    }
}

/// Translation from the source-index contour to the renderer's hotspot in radius units, for the
/// tips of [`measured_cursor_source`]. Tips below their defined size are painted on the same
/// hotspot (#19087), so it does not depend on the size.
pub fn sampled_cursor_offset(b: &BrushSettings, format: Option<photocraft_color::PixelFormat>) -> Option<[f32; 2]> {
    let t = measured_cursor_source(b, format)?;
    let (w, h) = (t.width as f32, t.height as f32);
    let (hx, hy) = crate::render::sampled_pixel_hotspot(w, h);
    // trace() uses texel INDEX centres. Convert them to the sampler's EDGE-space before
    // subtracting its exact hotspot; do not shift the already-correct even axis a second time.
    let scale = 2.0 / w.max(h);
    Some([(w * 0.5 + 0.5 - hx) * scale, (h * 0.5 + 0.5 - hy) * scale])
}

/// Trace the contour(s) above `thr` (resampled ~2x, capped at 160 px a side) and map them with
/// the same tip transform as `render::BrushContext::rasterize`.
fn trace(t: &GrayTile, thr: f32, xf: (f32, f32, f32, f32, f32)) -> Option<Vec<Vec<[f32; 2]>>> {
    let (sn, cs, fx, fy, ro) = xf;
    let (tw, th) = (t.width as f32, t.height as f32);
    let big = tw.max(th);
    let f = if big <= 160.0 { 2.0 } else { 160.0 / big };
    let (gw, gh) = (((tw * f).ceil() as usize).max(1), ((th * f).ceil() as usize).max(1));
    let mut vals = vec![0.0f32; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let (px, py) = ((gx as f32 + 0.5) / f - 0.5, (gy as f32 + 0.5) / f - 0.5);
            vals[gy * gw + gx] = sample(t, px, py);
        }
    }
    let mut rings: Vec<Vec<[f32; 2]>> = march(&vals, gw, gh, thr).into_iter().filter(|r| area(r) >= MIN_AREA * f * f).collect();
    if rings.is_empty() {
        return None;
    }
    rings.sort_by(|a, b| area(b).total_cmp(&area(a)));
    let mut tol = 0.5;
    let mut thin: Vec<Vec<[f32; 2]>>;
    loop {
        thin = rings.iter().map(|r| simplify(r, tol)).collect();
        if thin.iter().map(Vec::len).sum::<usize>() <= MAX_POINTS || tol >= 8.0 {
            break;
        }
        tol *= 1.5;
    }
    let mut budget = MAX_POINTS;
    thin.retain(|r| {
        let keep = r.len() >= 3 && r.len() <= budget;
        if keep {
            budget -= r.len();
        }
        keep
    });
    if thin.is_empty() {
        return None;
    }
    let s = 2.0 / big;
    let map = |[gx, gy]: [f32; 2]| {
        let (px, py) = ((gx + 0.5) / f - 0.5, (gy + 0.5) / f - 0.5);
        let (u, v) = ((px - tw / 2.0) * s * fx, -(py - th / 2.0) * s * ro * fy);
        let (ux, uy) = (u * cs - v * sn, u * sn + v * cs);
        [ux, -uy]
    };
    // Blunted after the mapping: flattening the tip (roundness) sharpens its corners.
    let rings: Vec<Vec<[f32; 2]>> = thin.into_iter().map(|r| blunt(r.into_iter().map(map).collect())).filter(|r| r.len() >= 3).collect();
    (!rings.is_empty() && rings.iter().flatten().all(|p| p[0].is_finite() && p[1].is_finite())).then_some(rings)
}

/// Pullback fraction along each incident edge when chamfering a corner sharper than
/// [`MIN_CORNER_DEGREES`]: keeps the tip's silhouette intact (~98 % extent) while replacing the
/// needle with two obtuse (> 90°) bevel corners whose miter stays near √2.
const CHAMFER_FRACTION: f32 = 0.02;
/// Minimum bevel chord length (in radius units) aimed for when chamfering a sharp corner, capped
/// at a quarter of the shorter incident edge so neighbouring chamfers never overlap.
const MIN_BEVEL_CHORD: f32 = 2e-4;
/// A corner whose widest safe chamfer (`0.25 * min(la, lb)`) still produces a chord no wider than
/// this is a zero-width fold-back spike and is dropped rather than chamfered.
const DEGENERATE_CHORD: f32 = 1e-5;

/// `ring` without its needle corners: zero-length edges and zero-width fold-back spikes are
/// dropped, and every remaining corner sharper than [`MIN_CORNER_DEGREES`] is chamfered into two
/// obtuse (> 90°) corners so its stroke miter stays bounded without collapsing flattened tips
/// (#23897, #26108).
fn blunt(mut ring: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    let max_cos = MIN_CORNER_DEGREES.to_radians().cos();
    let mut changed = true;
    while changed && ring.len() >= 3 {
        changed = false;
        let mut i = 0;
        while i < ring.len() && ring.len() >= 3 {
            let n = ring.len();
            let (p, prev, next) = (ring[i], ring[(i + n - 1) % n], ring[(i + 1) % n]);
            let (a, b) = ([prev[0] - p[0], prev[1] - p[1]], [next[0] - p[0], next[1] - p[1]]);
            let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
            let degenerate = if la <= f32::EPSILON || lb <= f32::EPSILON {
                true
            } else if (a[0] * b[0] + a[1] * b[1]) / (la * lb) > max_cos {
                // `|b/lb - a/la| = 2 sin(angle/2)` avoids catastrophic cancellation near 0°.
                let chord_per_d = (b[0] / lb - a[0] / la).hypot(b[1] / lb - a[1] / la);
                0.25 * la.min(lb) * chord_per_d <= DEGENERATE_CHORD
            } else {
                false
            };
            if degenerate {
                ring.remove(i);
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    if ring.len() < 3 {
        return ring;
    }
    // Single chamfer pass: each pullback is at most a quarter of the shorter incident edge, so
    // neighbouring chamfers never cross, original edge directions stay unchanged, and both new
    // corners are 90° + angle/2.
    let n = ring.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (p, prev, next) = (ring[i], ring[(i + n - 1) % n], ring[(i + 1) % n]);
        let (a, b) = ([prev[0] - p[0], prev[1] - p[1]], [next[0] - p[0], next[1] - p[1]]);
        let (la, lb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
        if la > f32::EPSILON && lb > f32::EPSILON && (a[0] * b[0] + a[1] * b[1]) / (la * lb) > max_cos {
            let short = la.min(lb);
            let chord_per_d = (b[0] / lb - a[0] / la).hypot(b[1] / lb - a[1] / la);
            let max_d = 0.25 * short;
            let d = if chord_per_d > 0.0 { (CHAMFER_FRACTION * short).max((MIN_BEVEL_CHORD / chord_per_d).min(max_d)) } else { max_d };
            let (ta, tb) = (d / la, d / lb);
            out.push([p[0] + a[0] * ta, p[1] + a[1] * ta]);
            out.push([p[0] + b[0] * tb, p[1] + b[1] * tb]);
        } else {
            out.push(p);
        }
    }
    out
}

/// Bilinear sample with zero outside (tips fade to nothing at their edges).
fn sample(t: &GrayTile, x: f32, y: f32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let get = |x: i64, y: i64| if x < 0 || y < 0 || x >= t.width as i64 || y >= t.height as i64 { 0.0 } else { t.get(x as u32, y as u32) };
    let a = get(x0, y0) + (get(x0 + 1, y0) - get(x0, y0)) * tx;
    let b = get(x0, y0 + 1) + (get(x0 + 1, y0 + 1) - get(x0, y0 + 1)) * tx;
    a + (b - a) * ty
}

/// Shoelace area of a ring.
fn area(r: &[[f32; 2]]) -> f32 {
    if r.len() < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        s += a[0] * b[1] - b[0] * a[1];
    }
    (s * 0.5).abs()
}

/// Link segments end-to-end into closed rings (quantised endpoint keys absorb float noise).
fn stitch(segs: Vec<([f32; 2], [f32; 2])>) -> Vec<Vec<[f32; 2]>> {
    let key = |p: [f32; 2]| ((p[0] * 4096.0).round() as i64, (p[1] * 4096.0).round() as i64);
    let mut ends: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, (a, b)) in segs.iter().enumerate() {
        ends.entry(key(*a)).or_default().push(i);
        ends.entry(key(*b)).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut rings = Vec::new();
    for s in 0..segs.len() {
        if used[s] {
            continue;
        }
        used[s] = true;
        let mut ring = vec![segs[s].0, segs[s].1];
        while let Some(tail) = ring.last().copied() {
            let Some(&next) = ends.get(&key(tail)).and_then(|c| c.iter().find(|&&i| !used[i])) else { break };
            used[next] = true;
            let (a, b) = segs[next];
            let p = if key(a) == key(tail) { b } else { a };
            if key(p) == key(ring[0]) {
                break;
            }
            ring.push(p);
        }
        if ring.len() >= 3 {
            rings.push(ring);
        }
    }
    rings
}

/// Marching squares over `v` (w by h samples at lattice nodes), outside treated as 0 so every
/// contour closes; returns rings in node coordinates.
fn march(v: &[f32], w: usize, h: usize, thr: f32) -> Vec<Vec<[f32; 2]>> {
    let val = |x: i64, y: i64| -> f32 { if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 { 0.0 } else { v[y as usize * w + x as usize] } };
    let lerp = |v0: f32, v1: f32, a: (f32, f32), b: (f32, f32)| -> [f32; 2] {
        let t = if (v1 - v0).abs() < 1e-9 { 0.5 } else { ((thr - v0) / (v1 - v0)).clamp(0.0, 1.0) };
        [a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t]
    };
    let mut segs: Vec<([f32; 2], [f32; 2])> = Vec::new();
    for y in -1..h as i64 {
        for x in -1..w as i64 {
            let (va, vb, vc, vd) = (val(x, y), val(x + 1, y), val(x + 1, y + 1), val(x, y + 1));
            let idx = u8::from(va >= thr) | (u8::from(vb >= thr) << 1) | (u8::from(vc >= thr) << 2) | (u8::from(vd >= thr) << 3);
            if idx == 0 || idx == 15 {
                continue;
            }
            let (fx, fy) = (x as f32, y as f32);
            let top = lerp(va, vb, (fx, fy), (fx + 1.0, fy));
            let right = lerp(vb, vc, (fx + 1.0, fy), (fx + 1.0, fy + 1.0));
            let bottom = lerp(vd, vc, (fx, fy + 1.0), (fx + 1.0, fy + 1.0));
            let left = lerp(va, vd, (fx, fy), (fx, fy + 1.0));
            let mid = (va + vb + vc + vd) * 0.25 >= thr;
            match idx {
                1 | 14 => segs.push((top, left)),
                2 | 13 => segs.push((top, right)),
                3 | 12 => segs.push((right, left)),
                4 | 11 => segs.push((right, bottom)),
                6 | 9 => segs.push((top, bottom)),
                7 | 8 => segs.push((left, bottom)),
                5 | 10 => {
                    let opposite = (idx == 5) != mid;
                    if opposite {
                        segs.push((top, right));
                        segs.push((left, bottom));
                    } else {
                        segs.push((top, left));
                        segs.push((right, bottom));
                    }
                }
                _ => {}
            }
        }
    }
    stitch(segs)
}
/// Douglas-Peucker on a closed ring (split at the point farthest from the first).
fn simplify(ring: &[[f32; 2]], tol: f32) -> Vec<[f32; 2]> {
    if ring.len() <= 4 {
        return ring.to_vec();
    }
    let (mut far, mut best) = (0, 0.0);
    for (i, p) in ring.iter().enumerate().skip(1) {
        let d = (p[0] - ring[0][0]).powi(2) + (p[1] - ring[0][1]).powi(2);
        if d > best {
            best = d;
            far = i;
        }
    }
    let mut open: Vec<[f32; 2]> = ring[far..].to_vec();
    open.push(ring[0]);
    let mut out = Vec::new();
    dp(&ring[..=far], tol, &mut out);
    out.pop();
    dp(&open, tol, &mut out);
    out.pop();
    out
}

/// Iterative Douglas-Peucker: keep the points of `pts` farther than `tol` from the chord.
fn dp(pts: &[[f32; 2]], tol: f32, out: &mut Vec<[f32; 2]>) {
    let n = pts.len();
    if n == 0 {
        return;
    }
    if n < 3 {
        out.extend_from_slice(pts);
        return;
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((i, j)) = stack.pop() {
        if j <= i + 1 {
            continue;
        }
        let (mut dmax, mut k) = (0.0f32, i);
        for m in i + 1..j {
            let d = seg_dist2(pts[m], pts[i], pts[j]);
            if d > dmax {
                dmax = d;
                k = m;
            }
        }
        if dmax > tol * tol {
            keep[k] = true;
            stack.push((i, k));
            stack.push((k, j));
        }
    }
    for (i, p) in pts.iter().enumerate() {
        if keep[i] {
            out.push(*p);
        }
    }
}

/// Squared distance from `p` to the segment `a`-`b`.
fn seg_dist2(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (abx, aby) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / (abx * abx + aby * aby).max(1e-12)).clamp(0.0, 1.0);
    (p[0] - a[0] - abx * t).powi(2) + (p[1] - a[1] - aby * t).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn max_radius(rings: &[Vec<[f32; 2]>]) -> f32 {
        rings.iter().flatten().fold(0.0f32, |m, p| m.max(p[0].hypot(p[1])))
    }

    /// The normal cursor of a rotated or flattened round tip is the same 50 % contour as the
    /// plain-circle path (#2744), and the full cursor reaches the whole radius.
    #[test]
    fn round_outlines_sit_on_the_half_coverage_contour() {
        for hardness in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let b = BrushSettings { size: 40.0, angle: 33.0, roundness: 0.4, hardness, ..Default::default() };
            let normal = tip_outline(&b, false).expect("a rotated round tip traces");
            let full = tip_outline(&b, true).expect("a rotated round tip traces");
            assert!((max_radius(&normal) - crate::half_coverage_radius(1.0, hardness)).abs() < 1e-4, "hardness {hardness}");
            assert!((max_radius(&full) - 1.0).abs() < 1e-4, "hardness {hardness}");
        }
    }

    /// A sampled tip traces its 50 % alpha contour, inside the tip's square; a blank tip has none.
    #[test]
    fn sampled_outlines_stay_inside_the_tip_and_blank_tips_have_none() {
        let disc = GrayTile::from_fn(32, 32, |x, y| {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            (1.0 - (dx * dx + dy * dy).sqrt() / 16.0).clamp(0.0, 1.0)
        });
        let b = BrushSettings { size: 20.0, tip: TipShape::Sampled(disc).into(), ..Default::default() };
        let rings = tip_outline(&b, false).expect("a sampled disc traces");
        assert!(rings.iter().all(|r| r.len() >= 3));
        assert!(rings.iter().flatten().all(|p| p[0].is_finite() && p[1].is_finite() && p[0].hypot(p[1]) <= 1.001));
        let blank = GrayTile::from_fn(8, 8, |_, _| 0.0);
        let b = BrushSettings { size: 20.0, tip: TipShape::Sampled(blank).into(), ..Default::default() };
        assert!(tip_outline(&b, false).is_none());
    }

    /// The sharpest corner of `rings`, in degrees.
    fn sharpest_corner(rings: &[Vec<[f32; 2]>]) -> f32 {
        let mut sharpest = 180.0f32;
        for r in rings {
            for i in 0..r.len() {
                let (p, prev, next) = (r[i], r[(i + r.len() - 1) % r.len()], r[(i + 1) % r.len()]);
                let (a, b) = ([prev[0] - p[0], prev[1] - p[1]], [next[0] - p[0], next[1] - p[1]]);
                let cos = (a[0] * b[0] + a[1] * b[1]) / (a[0].hypot(a[1]) * b[0].hypot(b[1]));
                sharpest = sharpest.min(if cos.is_finite() { cos.clamp(-1.0, 1.0).acos().to_degrees() } else { 0.0 });
            }
        }
        sharpest
    }

    /// A grainy tip with hair-thin strands traces no needle corners: the cursor's mitred joins
    /// would stretch them into lines far outside the tip (#23897).
    #[test]
    fn hairy_sampled_tips_trace_no_needle_corners() {
        // A blob with thin strands fanning out of it and specks around, as grunge brush tips have.
        let tip = GrayTile::from_fn(300, 300, |x, y| {
            let (dx, dy) = (x as f32 - 150.0, y as f32 - 150.0);
            let blob = dx.hypot(dy) < 40.0;
            let strand = (0..12).any(|k| {
                let a = k as f32 * 0.53 + 0.2;
                let (along, across) = (dx * a.cos() + dy * a.sin(), -dx * a.sin() + dy * a.cos());
                along > 0.0 && along < 145.0 && across.abs() < 0.6 + along * 0.002
            });
            let h = x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663);
            let speck = h % 97 == 0;
            if blob || strand || speck { 1.0 } else { 0.0 }
        });
        for roundness in [1.0, 0.3] {
            let b = BrushSettings { size: 300.0, roundness, angle: 17.0, tip: TipShape::Sampled(tip.clone()).into(), ..Default::default() };
            for full in [false, true] {
                let rings = tip_outline(&b, full).expect("a hairy tip traces");
                // A miter reaches 1 / sin(corner / 2) half-widths past its corner.
                let corner = sharpest_corner(&rings);
                assert!(1.0 / (corner.to_radians() / 2.0).sin() < 8.0, "roundness {roundness}, full {full}: a {corner}° corner");
            }
        }
    }

    /// A diamond tip flattened to low roundness keeps a flattened outline with no needle corners
    /// instead of losing its ring or collapsing and falling back to a full round cursor (#26108).
    #[test]
    fn flattened_diamond_tip_keeps_its_outline_at_low_roundness() {
        let large_diamond = GrayTile::from_fn(256, 256, |x, y| {
            let (dx, dy) = ((x as f32 - 127.5).abs(), (y as f32 - 127.5).abs());
            if dx + dy <= 112.0 { 1.0 } else { 0.0 }
        });
        let small_diamond = GrayTile::from_fn(64, 64, |x, y| {
            let (dx, dy) = ((x as f32 - 31.5).abs(), (y as f32 - 31.5).abs());
            if dx + dy <= 28.0 { 1.0 } else { 0.0 }
        });
        for (label, diamond) in [("256", large_diamond), ("64", small_diamond)] {
            for angle in [0.0f32, 35.0] {
                let (sn, cs) = angle.to_radians().sin_cos();
                for roundness in [0.15, 0.1, 0.05, 0.01] {
                    let b = BrushSettings { size: 200.0, roundness, angle, tip: TipShape::Sampled(diamond.clone()).into(), ..Default::default() };
                    for full in [false, true] {
                        let rings = tip_outline(&b, full)
                            .unwrap_or_else(|| panic!("{label} diamond lost outline at angle {angle}, roundness {roundness}, full {full}"));
                        assert!(rings.iter().all(|r| r.len() >= 3));
                        let corner = sharpest_corner(&rings);
                        assert!(1.0 / (corner.to_radians() / 2.0).sin() < 8.0, "{label} angle {angle}, roundness {roundness}, full {full}: a {corner}° corner");
                        // Measure extent along the tip's rotated major and minor axes.
                        let (mut major, mut minor) = (0.0f32, 0.0f32);
                        for p in rings.iter().flatten() {
                            let (ux, uy) = (p[0], -p[1]);
                            major = major.max((ux * cs + uy * sn).abs());
                            minor = minor.max((-ux * sn + uy * cs).abs());
                        }
                        assert!(major > 0.8, "{label} angle {angle}, roundness {roundness}, full {full}: major extent {major} collapsed");
                        assert!(minor <= roundness * 1.15, "{label} angle {angle}, roundness {roundness}, full {full}: minor extent {minor} not flat");
                    }
                }
            }
        }
    }

    /// A pointed leaf tip flattened to low roundness keeps its full length without unzipping (#26108).
    #[test]
    fn flattened_leaf_tip_keeps_its_outline_at_low_roundness() {
        let leaf = GrayTile::from_fn(65, 65, |x, y| {
            let dx = (x as f32 - 32.0) / 28.0;
            let dy = (y as f32 - 32.0).abs();
            if dx.abs() <= 1.0 && dy <= 10.0 * (1.0 - dx * dx) { 1.0 } else { 0.0 }
        });
        for roundness in [0.1, 0.05, 0.02] {
            let b = BrushSettings { size: 200.0, roundness, tip: TipShape::Sampled(leaf.clone()).into(), ..Default::default() };
            for full in [false, true] {
                let rings = tip_outline(&b, full).unwrap_or_else(|| panic!("leaf lost outline at roundness {roundness}, full {full}"));
                let corner = sharpest_corner(&rings);
                assert!(1.0 / (corner.to_radians() / 2.0).sin() < 8.0, "roundness {roundness}, full {full}: a {corner}° corner");
                let max_x = rings.iter().flatten().fold(0.0f32, |m, p| m.max(p[0].abs()));
                let max_y = rings.iter().flatten().fold(0.0f32, |m, p| m.max(p[1].abs()));
                assert!(max_x > 0.75, "roundness {roundness}, full {full}: leaf unzipped to max_x {max_x}");
                assert!(max_y <= roundness * 0.5, "roundness {roundness}, full {full}: max_y {max_y} not flat");
            }
        }
    }

    /// `blunt` chamfers thin slivers instead of collapsing them, while still dropping zero-width fold-backs.
    #[test]
    fn blunt_drops_degenerate_foldback_without_dropping_thin_sliver() {
        let sliver = blunt(vec![[-1.0, 0.0], [0.0, 0.05], [1.0, 0.0], [0.0, -0.05]]);
        assert!(sliver.len() >= 3);
        let span_x = sliver.iter().fold(0.0f32, |m, p| m.max(p[0])) - sliver.iter().fold(0.0f32, |m, p| m.min(p[0]));
        assert!(span_x > 1.9, "sliver width shrank to {span_x}");
        assert!(sharpest_corner(&[sliver]) >= MIN_CORNER_DEGREES - 0.1);

        let foldback = blunt(vec![[0.0, 0.0], [1.0, 0.0], [1.5, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        assert!(foldback.len() >= 3);
        assert!(sharpest_corner(&[foldback]) >= MIN_CORNER_DEGREES - 0.1);
    }

    /// Hostile brush data yields no outline instead of NaNs or a panic.
    #[test]
    fn hostile_settings_get_no_outline() {
        for size in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
            let b = BrushSettings { size, angle: 33.0, roundness: 0.5, ..Default::default() };
            assert!(tip_outline(&b, false).is_none(), "size {size}");
        }
        for angle in [f32::NAN, f32::INFINITY] {
            let b = BrushSettings { size: 40.0, angle, roundness: 0.5, ..Default::default() };
            assert!(tip_outline(&b, false).is_none(), "angle {angle}");
        }
    }

    /// The outline holds exactly the pixels one real dab paints, at 8, 16 and 32 bits: round, squashed,
    /// turned, flipped and square tips, a sampled tip with a hole, and sizes with a measured rim.
    #[test]
    fn aliased_outlines_hold_the_pixels_one_dab_paints() {
        let ring_tip = GrayTile::from_fn(24, 24, |x, y| {
            let d = (x as f32 - 11.5).hypot(y as f32 - 11.5) / 12.0;
            if (0.35..0.85).contains(&d) { 1.0 } else { 0.0 }
        });
        let mut brushes: Vec<BrushSettings> =
            [1.0, 2.0, 2.6, 3.0, 4.0, 4.4, 5.0, 9.0, 13.0, 17.0, 30.0].map(|size| BrushSettings { size, ..Default::default() }).into();
        brushes.extend([
            BrushSettings { size: 17.0, hardness: 0.0, ..Default::default() },
            BrushSettings { size: 9.0, roundness: 0.5, angle: 30.0, flip_x: true, ..Default::default() },
            BrushSettings { size: 9.0, roundness: 0.01, angle: 45.0, ..Default::default() },
            BrushSettings { size: 12.0, tip: TipShape::Sampled(ring_tip).into(), ..Default::default() },
            BrushSettings { size: 9.0, square: true, ..Default::default() },
            BrushSettings { size: 12.5, square: true, ..Default::default() },
        ]);
        // A bristle tip's print is wider than its Size (a fan's by 1.75 times, the other shapes' by 1.25): the click paints all of it.
        for shape in crate::BristleShape::ALL {
            for size in [6.0, 12.0] {
                let tip = crate::BristleTip { shape, ..Default::default() };
                brushes.push(BrushSettings { size, tip: TipShape::Bristle(tip).into(), ..Default::default() });
            }
        }
        for b in &brushes {
            for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
                let rings = aliased_outline(b, Some(fmt)).unwrap_or_default();
                for at in [[20.3, 15.6], [-7.5, 3.0]] {
                    let what = format!("{} px, roundness {}, hardness {}, {fmt:?} at {at:?}", b.size, b.roundness, b.hardness);
                    let pencil = BrushSettings {
                        aliased: true,
                        hardness: 1.0,
                        pencil_rim_hardness: Some(b.hardness),
                        flow: 1.0,
                        pressure_size: false,
                        color: [0.0, 0.0, 0.0, 1.0],
                        ..b.clone()
                    };
                    let mut s = photocraft_raster::Surface::new(fmt);
                    let ((cx, cy), (ox, oy)) = (crate::grid_center(at[0], at[1], b.size), crate::grid_center(0.0, 0.0, b.size));
                    // The Pencil's click is snapped to the grid before it is painted.
                    crate::render::render_stroke(&mut s, &pencil, &[crate::StrokePoint::new(f64::from(cx), f64::from(cy), 1.0)], None, false, 1.0);
                    let (dx, dy) = ((cx - ox) as i32, (cy - oy) as i32);
                    for y in -25..45 {
                        for x in -30..45 {
                            assert_eq!(holds(&rings, x - dx, y - dy), s.rgba(x, y)[3] > 0.0, "{what}: pixel ({x}, {y})");
                        }
                    }
                }
            }
        }
    }

    /// Whether pixel (`x`, `y`) lies inside `rings`: a ray to its right crosses an odd number of upright sides.
    fn holds(rings: &[Vec<[i32; 2]>], x: i32, y: i32) -> bool {
        let sides = rings.iter().flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])));
        sides.filter(|(a, b)| a[0] == b[0] && a[0] > x && a[1].min(b[1]) <= y && y < a[1].max(b[1])).count() % 2 == 1
    }

    /// Hostile sizes and poses never panic, and a tip too big to trace or that paints nothing has no outline.
    #[test]
    fn hostile_or_huge_aliased_tips_get_no_outline_or_a_finite_one() {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e9] {
            let _ = aliased_outline(&BrushSettings { size: v, ..Default::default() }, None);
            let _ = aliased_outline(&BrushSettings { size: 9.0, roundness: v, angle: v, hardness: v, ..Default::default() }, Some(PixelFormat::RGBA8));
        }
        assert!(aliased_outline(&BrushSettings { size: 5000.0, ..Default::default() }, None).is_none());
        let blank = GrayTile::from_fn(8, 8, |_, _| 0.0);
        assert!(aliased_outline(&BrushSettings { size: 9.0, tip: TipShape::Sampled(blank).into(), ..Default::default() }, None).is_none());
    }
}
