//! Displace, Shear, ZigZag (inverse mapping over the reference bounds).

use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::distort::remap;
use crate::image::{Edge, Image};
use crate::other::edge_of;
use crate::{Ctx, UndefinedAreas, ZigZagStyle};

/// Max displacement at 100 % scale and full map contrast, px.
const DISPLACE_PX: f32 = 128.0;

/// Bilinear read of channel `c` of a map at map-local coordinates (clamped).
fn map_sample(map: &Image, u: f32, v: f32, c: usize) -> f32 {
    let r = map.rect;
    let (w, h) = (r.width() as i32, r.height() as i32);
    let (fx, fy) = (u - 0.5, v - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (ax, ay) = (fx - x0, fy - y0);
    let g = |x: i32, y: i32| map.get(r.x0 + x.clamp(0, w - 1), r.y0 + y.clamp(0, h - 1), c);
    let (x0, y0) = (x0 as i32, y0 as i32);
    let top = g(x0, y0) + (g(x0 + 1, y0) - g(x0, y0)) * ax;
    let bot = g(x0, y0 + 1) + (g(x0 + 1, y0 + 1) - g(x0, y0 + 1)) * ax;
    top + (bot - top) * ay
}

/// Displace's horizontal or vertical scale in %, bounded as the filter's own ±999 % (the engine
/// clamps its parameters there too), so the reach of the read and the remap agree and stay small;
/// a non-finite scale moves nothing.
fn displace_scale(s: f32) -> f32 {
    if s.is_finite() { s.clamp(-999.0, 999.0) } else { 0.0 }
}

/// A map value's shift as a fraction of the full one. On an 8-bit map Photoshop's zero is level
/// 128, and each level is one 128th, so at 100 % a level moves one pixel (160 moves 32 px, 255
/// moves 127, 0 moves -128). Mid-grey as 127.5 with 255ths moved 160 by 32.6 px (#10444). A deeper
/// map has no level 128: its zero is its exact mid-grey, half (Photoshop's 16-bit 16384 of 32768),
/// which as level 127.5 moved 0.5 px at 100 %.
///
/// Values past the map's range (a 32-bit map's) shift no further than its ends, which bounds what
/// Displace reads ([`displace_source`]).
fn shift(m: f32, levels: bool) -> f32 {
    let m = m.clamp(0.0, 1.0);
    if levels { (m * 255.0 - 128.0) / 128.0 } else { (m - 0.5) * 2.0 }
}

/// Source rows [`displace_source`] reads at a time.
const SOURCE_BAND: i32 = 64;

/// The rect [`displace_source`] fills for output `area`: grown by the full shift and the bilinear
/// neighbours, whatever the frame.
fn displace_source_rect(area: Rect, scale: (f32, f32)) -> Rect {
    let (sx, sy) = (displace_scale(scale.0), displace_scale(scale.1));
    let reach = (sx.abs().max(sy.abs()) / 100.0 * DISPLACE_PX).ceil() as i32 + 2;
    area.inflate(reach)
}

/// What [`displace_source`] allocates for output `area`, for filter admission: the source, one
/// band of source rows (its runs hold at most the source's width of distinct columns) and its
/// per-coordinate indices. The frame isn't in it: a layer pixel far past the canvas widens the
/// frame, not what Displace reads.
pub(crate) fn displace_source_bytes(area: Rect, scale: (f32, f32), channels: usize) -> u64 {
    let rect = displace_source_rect(area, scale);
    let (w, h) = (u64::from(rect.width()), u64::from(rect.height()));
    let floats = (channels as u64).saturating_mul(4);
    let source = w.saturating_mul(h).saturating_mul(floats);
    let band = w.saturating_mul(h.min(SOURCE_BAND as u64)).saturating_mul(floats);
    // Per column its frame coordinate, sorted copy, run and span; per row the first three.
    let index = w.saturating_mul(8 + 4 + 8 + 24).saturating_add(h.saturating_mul(8 + 4 + 8));
    source.saturating_add(band).saturating_add(index)
}

/// The pixels Displace samples for output `area` in the frame `bounds`, with the frame's undefined
/// areas filled in: the map moves a pixel by at most the full shift, so `area` grown by it (and by
/// the bilinear neighbours) is all it reads. The frame takes in a layer's pixels past the canvas,
/// and reading all of it allocated the gap to one far off-canvas pixel. Wrapping reads the
/// frame's far side, so each axis reads its runs of source pixels separately.
pub(crate) fn displace_source(surface: &Surface, area: Rect, bounds: Rect, scale: (f32, f32), undefined: UndefinedAreas) -> Image {
    let rect = displace_source_rect(area, scale);
    let mut img = Image::new(rect, surface.channels());
    if bounds.is_empty() {
        return img;
    }
    let edge = edge_of(undefined);
    // Each of the rect's coordinates on an axis as the frame's it reads (`None`: transparent), as
    // `Image::get_edge` reads it.
    let axis = |lo: i32, hi: i32, f0: i32, f1: i32| -> Vec<Option<i32>> {
        (lo..hi)
            .map(|v| match edge {
                _ if (f0..f1).contains(&v) => Some(v),
                Edge::Transparent => None,
                Edge::Repeat => Some(v.clamp(f0, f1 - 1)),
                Edge::Wrap => Some(f0 + (v - f0).rem_euclid(f1 - f0)),
            })
            .collect()
    };
    let (xs, ys) = (axis(rect.x0, rect.x1, bounds.x0, bounds.x1), axis(rect.y0, rect.y1, bounds.y0, bounds.y1));
    // The runs of consecutive coordinates an axis reads.
    let runs = |m: &[Option<i32>]| {
        let mut v: Vec<i32> = m.iter().flatten().copied().collect();
        v.sort_unstable();
        v.dedup();
        let mut runs: Vec<(i32, i32)> = Vec::new();
        for c in v {
            match runs.last_mut() {
                Some(r) if r.1 == c => r.1 += 1,
                _ => runs.push((c, c + 1)),
            }
        }
        runs
    };
    let (xr, yr) = (runs(&xs), runs(&ys));
    // A row's spans `(at, x run, first x, width)` of pixels read side by side from one x run.
    let mut spans: Vec<(usize, usize, i32, i32)> = Vec::new();
    for (i, sx) in xs.iter().enumerate() {
        let Some(sx) = *sx else { continue };
        let run = xr.partition_point(|r| r.1 <= sx);
        match spans.last_mut() {
            Some((at, r, x0, n)) if *r == run && *at + *n as usize == i && *x0 + *n == sx => *n += 1,
            _ => spans.push((i, run, sx, 1)),
        }
    }
    // Source rows are read a band at a time, so the copy holds little more than the result.
    let (w, ch) = (rect.width() as usize, img.ch);
    for &(y0, y1) in &yr {
        for b0 in (y0..y1).step_by(SOURCE_BAND as usize) {
            let b1 = (b0 + SOURCE_BAND).min(y1);
            let band: Vec<Image> = xr.iter().map(|&(x0, x1)| Image::read(surface, Rect::new(x0, b0, x1, b1))).collect();
            for (j, sy) in ys.iter().enumerate() {
                let Some(sy) = sy.filter(|sy| (b0..b1).contains(sy)) else { continue };
                for &(at, run, x0, n) in &spans {
                    let d = (j * w + at) * ch;
                    img.data[d..d + n as usize * ch].copy_from_slice(band[run].row(Rect::new(x0, sy, x0 + n, sy + 1)));
                }
            }
        }
    }
    img
}

/// Where Displace with Wrap samples for the pixel centre `at` moved by `by` on an axis whose frame starts at `start`: a
/// position between a copy of the last column (row) and the first one after it reads the last
/// alone, as the reference application does, not a mix of the frame's two edges (#27275). Less than `near` pixels
/// short of the first one, it reads the first. The side is decided in `f64`: far from the canvas origin the `f32`
/// position is rounded by more than `near`.
fn wrap_seam(at: f32, by: f32, start: i32, size: u32, near: f32) -> f32 {
    let p = f64::from(at) + f64::from(by);
    let i = (p - 0.5).floor();
    let size = i64::from(size.max(1));
    if (i as i64 - i64::from(start)).rem_euclid(size) != size - 1 {
        return at + by;
    }
    let (last, first) = (i + 0.5, i + 1.5);
    (if first - p < f64::from(near) { first } else { last }) as f32
}

/// The `near` of [`wrap_seam`] for an axis with a full shift of `scale` pixels: a rounding error, and on a deeper map
/// one 16-bit level as well, because mid-grey there is stored as 32767 or 32768 of 65535 and must move nothing.
fn seam_near(scale: f32, map_8bit: bool) -> f32 {
    if map_8bit { 1e-3 } else { 1e-3 + scale.abs() / 65535.0 }
}

/// Displace: the map's first channel shifts pixels horizontally and its
/// second (or first, for one-channel maps) vertically; level 128 (half, on a deeper map) = no shift.
/// The map is stretched over the bounds or tiled from their top-left. `src` is
/// [`displace_source`]'s: the bounds' undefined areas are already filled in around `out`. `map`
/// comes with whether it is an 8-bit one.
pub(crate) fn displace(
    src: &Image,
    out: Rect,
    ctx: &Ctx,
    scale: (f32, f32),
    stretch: bool,
    undefined: UndefinedAreas,
    map: Option<(&Image, bool)>,
) -> Vec<f32> {
    let Some((map, map_8bit)) = map.filter(|(m, _)| !m.rect.is_empty()) else { return src.crop(out) };
    let b = ctx.bounds;
    let (mw, mh) = (map.rect.width() as f32, map.rect.height() as f32);
    let (bw, bh) = (b.width().max(1) as f32, b.height().max(1) as f32);
    // Colour channels of the map (alpha excluded when present: 2 = gray+alpha, 4 = RGBA…).
    let vc = if map.ch >= 3 { 1 } else { 0 };
    let (sx, sy) = (displace_scale(scale.0) / 100.0 * DISPLACE_PX, displace_scale(scale.1) / 100.0 * DISPLACE_PX);
    let (near_x, near_y) = (seam_near(sx, map_8bit), seam_near(sy, map_8bit));
    // Align pixel indices when stretching, then restore the centre offset that map_sample
    // subtracts (#27274). Multiply before dividing, in `f64`: a pixel that lands on a map sample
    // must read it alone, as a trace of its neighbour can tip Wrap to the opposite edge. Keep the
    // original arithmetic on an axis that already fits.
    let stretched = |local: f32, span: f32, size: f32| {
        if span == size { local / span * size } else { (f64::from(local - 0.5) * f64::from(size) / f64::from(span) + 0.5) as f32 }
    };
    remap(src, out, &Ctx { bounds: src.rect, ..*ctx }, Edge::Repeat, |x, y| {
        let (lx, ly) = (x - b.x0 as f32, y - b.y0 as f32);
        let (u, v) = if stretch { (stretched(lx, bw, mw), stretched(ly, bh, mh)) } else { (lx.rem_euclid(mw), ly.rem_euclid(mh)) };
        let dx = shift(map_sample(map, u, v, 0), map_8bit) * sx;
        let dy = shift(map_sample(map, u, v, vc), map_8bit) * sy;
        match undefined {
            UndefinedAreas::Wrap => (wrap_seam(x, dx, b.x0, b.width(), near_x), wrap_seam(y, dy, b.y0, b.height(), near_y)),
            _ => (x + dx, y + dy),
        }
    })
}

/// The second derivative at each of the sorted points `(t, value)` of the natural cubic spline through them, which has no
/// bend at both ends (#31926). Two points give a straight line.
fn spline_bends(pts: &[[f32; 2]]) -> Vec<f64> {
    let slope = |a: [f32; 2], b: [f32; 2]| (f64::from(b[1]) - f64::from(a[1])) / span(a, b);
    let mut bends = vec![0.0; pts.len()];
    // Gaussian elimination of the tridiagonal system, then back from the last point.
    let mut factors = vec![0.0; pts.len()];
    for (i, w) in pts.windows(3).enumerate() {
        let (before, after) = (span(w[0], w[1]), span(w[1], w[2]));
        let pivot = 2.0 * (before + after) - before * factors[i];
        factors[i + 1] = after / pivot;
        bends[i + 1] = (6.0 * (slope(w[1], w[2]) - slope(w[0], w[1])) - before * bends[i]) / pivot;
    }
    for i in (1..pts.len().saturating_sub(1)).rev() {
        bends[i] -= factors[i] * bends[i + 1];
    }
    bends
}

fn span(a: [f32; 2], b: [f32; 2]) -> f64 {
    (f64::from(b[0]) - f64::from(a[0])).max(1e-6)
}

/// The spline through the sorted points `pts`, which bends by `bends` ([`spline_bends`]), at `t`. Past the ends it keeps
/// the value of the last point.
fn curve_at(pts: &[[f32; 2]], bends: &[f64], t: f64) -> f64 {
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return 0.0 };
    if t <= f64::from(first[0]) {
        return first[1].into();
    }
    if t >= f64::from(last[0]) {
        return last[1].into();
    }
    let i = pts.windows(2).position(|w| t <= f64::from(w[1][0])).unwrap_or(0);
    let (from, to, h) = (pts[i], pts[i + 1], span(pts[i], pts[i + 1]));
    let b = (t - f64::from(from[0])) / h;
    let a = 1.0 - b;
    let bend = ((a * a * a - a) * bends[i] + (b * b * b - b) * bends[i + 1]) * h * h / 6.0;
    a * f64::from(from[1]) + b * f64::from(to[1]) + bend
}

/// The curve Shear bends the rows along (#31925): through `[t, offset]` points, t from the first row (0) to the last
/// (1), offset in half-heights. The Shear dialog draws this same curve (#31924).
#[derive(Clone, Debug, PartialEq)]
pub struct ShearCurve {
    points: Vec<[f32; 2]>,
    bends: Vec<f64>,
}

impl ShearCurve {
    /// The curve through `points` as the filter reads them: each limited to t 0..1 and offset -1..1, sorted by t, and of
    /// points closer than 1e-6 in t only the first kept. A point with a NaN is left out.
    pub fn new(points: &[[f32; 2]]) -> Self {
        let mut points: Vec<[f32; 2]> =
            points.iter().filter(|p| !p[0].is_nan() && !p[1].is_nan()).map(|p| [p[0].clamp(0.0, 1.0), p[1].clamp(-1.0, 1.0)]).collect();
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        points.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6);
        let bends = spline_bends(&points);
        Self { points, bends }
    }

    /// The points the curve goes through, as [`ShearCurve::new`] kept them.
    pub fn points(&self) -> &[[f32; 2]] {
        &self.points
    }

    /// The offset at `t`, in half-heights. Past the ends it keeps the value of the last point; no points give 0.
    pub fn at(&self, t: f64) -> f64 {
        curve_at(&self.points, &self.bends, t)
    }
}

/// Shear: each row shifts horizontally by the curve through `points` (`[t, offset]`, t from the first row to the last,
/// offset in half-heights, #31925).
pub(crate) fn shear(src: &Image, out: Rect, ctx: &Ctx, points: &[[f32; 2]], undefined: UndefinedAreas) -> Vec<f32> {
    let b = ctx.bounds;
    let curve = ShearCurve::new(points);
    let (half, last) = (f64::from(b.height()) / 2.0, (f64::from(b.height()) - 1.0).max(1.0));
    // Per-row offsets are shared by every pixel of the row. Whole widths change nothing in a wrapped image, and the columns
    // stay exact without them: the curve swings far past two points that are close together.
    let turn = if undefined == UndefinedAreas::Wrap { f64::from(b.width().max(1)) } else { f64::INFINITY };
    let rows: Vec<f32> = (out.y0..out.y1).map(|y| (curve.at((f64::from(y) - f64::from(b.y0)) / last) * half % turn) as f32).collect();
    remap(src, out, ctx, edge_of(undefined), |x, y| {
        let i = ((y - 0.5) as i32 - out.y0).clamp(0, rows.len() as i32 - 1) as usize;
        (x - rows[i], y)
    })
}

/// ZigZag: ripples inside the bounds' inscribed ellipse. The displacement
/// is measured in pixels along the longer axis, independent of image size.
pub(crate) fn zigzag(src: &Image, out: Rect, ctx: &Ctx, amount: f32, ridges: f32, style: ZigZagStyle) -> Vec<f32> {
    let b = ctx.bounds;
    let a = (amount / 100.0).clamp(-1.0, 1.0);
    let k = ridges.clamp(0.0, 20.0);
    if b.is_empty() || a == 0.0 || k == 0.0 {
        return src.crop(out);
    }
    let (rx, ry) = (b.width() as f32 / 2.0, b.height() as f32 / 2.0);
    let (cx, cy) = (b.x0 as f32 + rx, b.y0 as f32 + ry);
    let scale = rx.max(ry);
    remap(src, out, ctx, Edge::Repeat, |sx, sy| {
        // The fit uses integer pixel positions. Convert back to sample centres below.
        let (x, y) = (sx - 0.5, sy - 0.5);
        let (p, q) = ((x - cx) / rx, (y - cy) / ry);
        let u = p.hypot(q);
        if u >= 1.0 || u == 0.0 {
            return (sx, sy);
        }
        let wave = a * (1.0 - u) * (std::f32::consts::PI * k * u).sin().powi(2);
        let (x, y) = match style {
            ZigZagStyle::OutFromCenter => {
                let shift = 50.0 * wave / (scale * u);
                (x - shift * rx * p, y - shift * ry * q)
            }
            ZigZagStyle::PondRipples => {
                let shift = 200.0 * wave / scale;
                (x + shift * rx, y + shift * ry)
            }
            ZigZagStyle::AroundCenter => {
                let (sin, cos) = (-200.0 / 57.0 * wave).sin_cos();
                (cx + rx * (p * cos - q * sin), cy + ry * (p * sin + q * cos))
            }
        };
        (x + 0.5, y + 0.5)
    })
}

#[cfg(test)]
mod tests {
    use super::{curve_at, spline_bends};

    #[test]
    fn curve_passes_through_points_and_clamps() {
        let at = |pts: &[[f32; 2]], t: f64| curve_at(pts, &spline_bends(pts), t) as f32;
        let pts = [[0.0, 0.0], [0.5, 0.4], [1.0, -0.2]];
        assert!((at(&pts, 0.5) - 0.4).abs() < 1e-6);
        assert!((at(&pts, 1.0) + 0.2).abs() < 1e-6);
        assert_eq!(at(&pts, -1.0), 0.0);
        assert_eq!(at(&[[0.0, 0.3], [1.0, 0.3]], 0.42), 0.3);
    }
}
