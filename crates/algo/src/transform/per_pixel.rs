//! Bicubic by a perspective map (a Distort): each destination pixel is filtered for its own
//! reduction, along each source axis, because no single prefilter fits a map that shrinks every
//! part of the source by a different amount (#4864, #27069).
//!
//! The source is reduced by 2⁻ᵃ along x and 2⁻ᵇ along y into octave cells (a, b), (0, 0) being the
//! source itself. A pixel samples, along each axis, the finest octave no smaller than its own
//! factor, with a Keys kernel widened by what that octave leaves, and fades into the next octave
//! before the kernel gets twice as wide. Cells are built only where a pixel reads them.

use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Interrupt, Surface};

use super::{Homography, axis_factors, footprint};
use crate::resample::{Resample, keys_weight, resize_until, scaled_rect};

/// Octaves per axis: the last one, 2⁻⁶, is the 1/64 every prefilter stops at.
const LEVELS: usize = 7;
/// Where in an octave the cross-fade into the next one starts: its top quarter.
const FADE_START: f64 = 0.75;
/// How far a pixel can read from its source point, in source pixels, at the coarsest octave: a
/// cell's own filter reaches 2 · 2ᵃ + 4, and the sampler's widened kernel under 4 · 2ᵃ.
const REACH: i32 = 6 * 64 + 8;
/// The most taps of a kernel widened to twice its size.
const TAPS: usize = 9;

/// Octave `a`'s reduction, 2⁻ᵃ.
fn octave_scale(a: usize) -> f64 {
    (-(a as f64)).exp2()
}

/// A warp's setup, as `warp` computes it.
pub(super) struct Map<'a> {
    pub h: &'a Homography,
    pub inv: &'a Homography,
    pub src_rect: Rect,
    /// The sign of the inverse w on the side of the horizon that is drawn, if there is one.
    pub front: Option<f64>,
    /// The sign w keeps over the whole source, if it keeps one, and the least inverse w there.
    pub side: Option<f64>,
    pub w_lo: f64,
}

impl Map<'_> {
    fn cell(&self, a: usize, b: usize) -> Rect {
        scaled_rect(self.src_rect, octave_scale(a), octave_scale(b))
    }
}

/// One axis of a pixel's filter: the octaves it samples, each with the factor (1 to 2) its kernel
/// is widened by and its weight (0 for an octave it doesn't read).
#[derive(Clone, Copy)]
struct Axis([(usize, f64, f64); 2]);

impl Axis {
    /// The filter for a reduction by `f`.
    fn new(f: f64) -> Self {
        let e = (-f.log2()).clamp(0.0, (LEVELS - 1) as f64);
        let a = e.floor();
        let t = e - a;
        let next = if a as usize + 1 < LEVELS { ((t - FADE_START) / (1.0 - FADE_START)).max(0.0) } else { 0.0 };
        Self([(a as usize, t.exp2(), 1.0 - next), (a as usize + 1, 1.0, next)])
    }

    fn entries(&self) -> impl Iterator<Item = (usize, f64, f64)> + '_ {
        self.0.iter().copied().filter(|e| e.2 > 0.0)
    }
}

/// A destination pixel's filter: its source point, each axis's octaves, and how much of the pixel
/// the warped source covers (the outline's antialiasing).
struct PixelFilter {
    u: f64,
    v: f64,
    x: Axis,
    y: Axis,
    coverage: f64,
}

/// The filter of destination pixel (`x`, `y`), or `None` when it draws nothing.
fn pixel_filter(map: &Map, x: i32, y: i32) -> Option<PixelFilter> {
    let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    if map.front.is_some_and(|s| s * map.inv.w(px, py) <= 0.0) {
        return None;
    }
    let (u, v) = map.inv.apply(px, py);
    if !u.is_finite() || !v.is_finite() {
        return None;
    }
    // The pixel's extent in source pixels, and the share of it that lies on the source.
    let back = map.inv.jacobian(px, py);
    let share = |p: f64, extent: f64, lo: i32, hi: i32| {
        let e = if extent.is_finite() && extent > 1e-12 { extent } else { 1.0 };
        (((p + e / 2.0).min(f64::from(hi)) - (p - e / 2.0).max(f64::from(lo))) / e).clamp(0.0, 1.0)
    };
    let r = map.src_rect;
    let coverage = share(u, back[0].abs() + back[1].abs(), r.x0, r.x1) * share(v, back[2].abs() + back[3].abs(), r.y0, r.y1);
    if coverage.is_nan() || coverage <= 0.0 {
        return None;
    }
    // Close to the horizon the extent at the pixel's centre reaches much further than the pixel does.
    // Tiles are skipped by their exact footprint, so a pixel must be too, or a clip would change it.
    let centred = u >= f64::from(r.x0) && u <= f64::from(r.x1) && v >= f64::from(r.y0) && v <= f64::from(r.y1);
    if !centred && footprint(&Rect::new(x, y, x + 1, y + 1), map.inv, map.side, map.w_lo, r, 0).is_empty() {
        return None;
    }
    // Unlike a whole-layer factor, one just below 1 isn't rounded to 1: the filter must change
    // continuously from pixel to pixel.
    let keep = |f: f64| if f.is_finite() && f > 0.0 { f.clamp(1.0 / 64.0, 1.0) } else { 1.0 };
    let (fx, fy) = axis_factors(map.h.jacobian(u, v), keep);
    Some(PixelFilter { u, v, x: Axis::new(fx), y: Axis::new(fy), coverage })
}

/// The first and last pixel a kernel widened by `r` reads around `p`, before the edge clamps them.
fn tap_span(p: f64, r: f64) -> (i64, i64) {
    (((p - 2.0 * r).floor() as i64).saturating_add(1), ((p + 2.0 * r).ceil() as i64).saturating_sub(1))
}

/// Pixel `i` of a row `lo..hi`, whose edges repeat outwards (the pixel stretch, #3773).
fn edge(i: i64, lo: i32, hi: i32) -> i32 {
    i.min(i64::from(hi) - 1).max(i64::from(lo)) as i32
}

/// The taps of the Keys (−0.75) kernel widened by `r` around `p` in a row `lo..hi`: offsets from
/// `start`, normalised weights, and how many. At `r` = 1 they are Bicubic's four.
fn taps(p: f64, r: f64, (lo, hi): (i32, i32), start: i32) -> ([usize; TAPS], [f64; TAPS], usize) {
    let (mut at, mut weight) = ([0; TAPS], [0.0; TAPS]);
    let (first, last) = tap_span(p, r);
    let (mut n, mut sum) = (0, 0.0);
    for ((i, slot), w) in (first..=last).zip(&mut at).zip(&mut weight) {
        *slot = usize::try_from(i64::from(edge(i, lo, hi)) - i64::from(start)).unwrap_or(usize::MAX);
        *w = keys_weight((p - i as f64) / r, -0.75);
        sum += *w;
        n += 1;
    }
    weight.iter_mut().for_each(|w| *w /= sum);
    (at, weight, n)
}

/// What one destination tile reads: per cell, the box of every tap its pixels take there.
struct Plan {
    tile: Rect,
    windows: Vec<(usize, usize, Rect)>,
}

fn plan(tile: Rect, foot: Rect, map: &Map, src: &Surface) -> Option<Plan> {
    if foot.is_empty() || !src.has_tiles_in(foot.inflate(REACH)) {
        return None;
    }
    let cells: [[Rect; LEVELS]; LEVELS] = std::array::from_fn(|a| std::array::from_fn(|b| map.cell(a, b)));
    let mut boxes = [[Rect::EMPTY; LEVELS]; LEVELS];
    for y in tile.y0..tile.y1 {
        for x in tile.x0..tile.x1 {
            let Some(f) = pixel_filter(map, x, y) else { continue };
            for (a, rx, _) in f.x.entries() {
                for (b, ry, _) in f.y.entries() {
                    let cell = cells[a][b];
                    let (x0, x1) = tap_span(f.u * octave_scale(a) - 0.5, rx);
                    let (y0, y1) = tap_span(f.v * octave_scale(b) - 0.5, ry);
                    let (cx, cy) = (|i| edge(i, cell.x0, cell.x1), |i| edge(i, cell.y0, cell.y1));
                    boxes[a][b] = boxes[a][b].union(&Rect::new(cx(x0), cy(y0), cx(x1) + 1, cy(y1) + 1));
                }
            }
        }
    }
    let windows: Vec<_> =
        boxes.iter().enumerate().flat_map(|(a, row)| row.iter().enumerate().map(move |(b, r)| (a, b, *r))).filter(|w| !w.2.is_empty()).collect();
    (!windows.is_empty()).then_some(Plan { tile, windows })
}

/// The source pixels an octave `a` reduction reads for its pixels `lo..hi`: its filter reaches under
/// 2 · 2ᵃ past a pixel's own.
fn reads(a: usize, lo: i32, hi: i32) -> (i32, i32) {
    let (scale, pad) = (1i64 << a, if a > 0 { (2i64 << a) + 4 } else { 0 });
    let at = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (at(i64::from(lo) * scale - pad), at(i64::from(hi) * scale + pad))
}

/// The tiles of `src` that touch `need`, without what lies outside `bounds`.
fn crop(src: &Surface, bounds: Rect, need: Rect) -> Result<Surface, AllocationError> {
    let mut out = Surface::with_default(src.format(), &src.default_pixel());
    for c in need.intersect(&bounds).tiles() {
        let Some(tile) = src.tile(c) else { continue };
        let inside = c.rect().intersect(&bounds);
        if inside == c.rect() {
            out.put_tiles([(c, tile.clone())]);
        } else {
            out.try_write_region(inside, &src.try_read_region(inside)?)?;
        }
    }
    Ok(out)
}

/// The cells (`a`, 0..) with the pixels of `parts`, sharing the reduction along x. Reductions repeat
/// the source rect's edges, so that only a pixel's coverage softens the outline.
fn build_cells(src: &Surface, map: &Map, a: usize, parts: &[Rect; LEVELS], ctl: &Interrupt) -> Result<[Option<Surface>; LEVELS], AllocationError> {
    let mut cells: [Option<Surface>; LEVELS] = Default::default();
    let wanted = || parts.iter().enumerate().filter(|(b, part)| (a, *b) != (0, 0) && !part.is_empty());
    let rows = wanted().map(|(b, part)| {
        let (y0, y1) = reads(b, part.y0, part.y1);
        Rect::new(part.x0, y0, part.x1, y1)
    });
    let need = rows.fold(Rect::EMPTY, |r, w| r.union(&w));
    if need.is_empty() || ctl.cancelled() {
        return Ok(cells);
    }
    let (x0, x1) = reads(a, need.x0, need.x1);
    let mut columns = crop(src, map.src_rect, Rect::new(x0, need.y0, x1, need.y1))?;
    if a > 0 {
        columns = resize_until(&columns, octave_scale(a), 1.0, Resample::Bicubic, Some(map.src_rect), ctl);
    }
    let bounds = map.cell(a, 0);
    for (b, part) in wanted() {
        let (y0, y1) = reads(b, part.y0, part.y1);
        let cell = crop(&columns, bounds, Rect::new(part.x0, y0, part.x1, y1))?;
        cells[b] = Some(if b > 0 { resize_until(&cell, 1.0, octave_scale(b), Resample::Bicubic, Some(bounds), ctl) } else { cell });
    }
    Ok(cells)
}

/// The premultiplied pixels `px` of the part `at` of a cell that covers `cell`.
struct Window {
    at: Rect,
    cell: Rect,
    px: Vec<f32>,
}

/// The pixels of a planned tile, `N` channels each (alpha last), or `None` when it stays empty.
fn render<const N: usize>(plan: &Plan, map: &Map, cells: &[[Option<Surface>; LEVELS]], src: &Surface) -> Result<Option<Vec<f32>>, AllocationError> {
    let surface = |a: usize, b: usize| if (a, b) == (0, 0) { Some(src) } else { cells.get(a)?.get(b)?.as_ref() };
    if !plan.windows.iter().any(|&(a, b, r)| surface(a, b).is_some_and(|s| s.has_tiles_in(r))) {
        return Ok(None);
    }
    let mut windows: [[Option<Window>; LEVELS]; LEVELS] = Default::default();
    for &(a, b, r) in &plan.windows {
        let Some(s) = surface(a, b) else { continue };
        let mut px = s.try_read_region(r)?;
        for p in px.as_chunks_mut::<N>().0 {
            let alpha = p[N - 1];
            p[..N - 1].iter_mut().for_each(|v| *v *= alpha);
        }
        windows[a][b] = Some(Window { at: r, cell: map.cell(a, b), px });
    }
    let tile = plan.tile;
    let width = tile.width() as usize;
    let len = width.checked_mul(tile.height() as usize).and_then(|v| v.checked_mul(N)).ok_or(AllocationError::SizeOverflow)?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len.saturating_mul(4) })?;
    out.resize(len, 0.0f32);
    let mut any = false;
    let pixels = (tile.y0..tile.y1).flat_map(|y| (tile.x0..tile.x1).map(move |x| (x, y)));
    for ((x, y), dst) in pixels.zip(out.as_chunks_mut::<N>().0) {
        let Some(f) = pixel_filter(map, x, y) else { continue };
        let mut acc = [0.0f64; N];
        for (a, rx, wx) in f.x.entries() {
            for (b, ry, wy) in f.y.entries() {
                let Some(Window { at: window, cell, px }) = &windows[a][b] else { continue };
                let (cols, col_weights, nx) = taps(f.u * octave_scale(a) - 0.5, rx, (cell.x0, cell.x1), window.x0);
                let (rows, row_weights, ny) = taps(f.v * octave_scale(b) - 0.5, ry, (cell.y0, cell.y1), window.y0);
                let px = px.as_chunks::<N>().0;
                for (row, row_weight) in rows.iter().zip(row_weights).take(ny) {
                    let Some(line) = row.checked_mul(window.width() as usize).and_then(|o| px.get(o..)) else { continue };
                    let mut sum = [0.0f64; N];
                    for (col, w) in cols.iter().zip(col_weights).take(nx) {
                        let Some(p) = line.get(*col) else { continue };
                        sum.iter_mut().zip(p).for_each(|(s, v)| *s += f64::from(*v) * w);
                    }
                    let k = row_weight * wx * wy;
                    acc.iter_mut().zip(sum).for_each(|(t, s)| *t += s * k);
                }
            }
        }
        // The colour is divided by the unclamped alpha, which can overshoot 1 (#6203).
        let raw = acc[N - 1];
        let alpha = (raw * f.coverage).clamp(0.0, 1.0);
        if alpha.is_nan() || alpha <= 0.0 {
            continue;
        }
        any = true;
        for (d, s) in dst.iter_mut().zip(acc) {
            *d = (s / raw) as f32;
        }
        dst[N - 1] = alpha as f32;
    }
    Ok(any.then_some(out))
}

/// Maps `f` over `items`, in parallel on native.
fn for_all<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R, AllocationError> + Sync + Send) -> Result<Vec<R>, AllocationError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        items.par_iter().map(f).collect()
    }
    #[cfg(target_arch = "wasm32")]
    items.iter().map(f).collect()
}

/// Draws the destination `tiles`, each with its source footprint. `src` has an alpha channel. A
/// cancelled `ctl` leaves the result incomplete; the caller discards it.
pub(super) fn warp(src: &Surface, map: &Map, tiles: &[(Rect, Rect)], ctl: &Interrupt) -> Result<Surface, AllocationError> {
    let plans = for_all(tiles, |&(tile, foot)| Ok(if ctl.cancelled() { None } else { plan(tile, foot, map, src) }))?;
    let plans: Vec<Plan> = plans.into_iter().flatten().collect();
    let mut parts = [[Rect::EMPTY; LEVELS]; LEVELS];
    for &(a, b, r) in plans.iter().flat_map(|p| &p.windows) {
        parts[a][b] = parts[a][b].union(&r);
    }
    let mut cells: Vec<[Option<Surface>; LEVELS]> = Vec::with_capacity(LEVELS);
    for (a, parts) in parts.iter().enumerate() {
        cells.push(build_cells(src, map, a, parts, ctl)?);
        ctl.progress(0.2 * (a + 1) as f32 / LEVELS as f32);
    }
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(Surface::new(src.format()));
    for_all(&plans, |p| {
        if ctl.cancelled() {
            return Ok(());
        }
        let px = match src.format().channels() {
            2 => render::<2>(p, map, &cells, src)?,
            4 => render::<4>(p, map, &cells, src)?,
            5 => render::<5>(p, map, &cells, src)?,
            // Gray, RGB or Lab, and CMYK, each with alpha, are all there is.
            _ => None,
        };
        // Written as soon as it is done, so only the tiles in flight hold `f32` pixels (#7807).
        if let Some(px) = px {
            out.lock().unwrap_or_else(std::sync::PoisonError::into_inner).try_write_region(p.tile, &px)?;
        }
        let k = finished.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        ctl.progress(0.2 + 0.78 * k as f32 / plans.len() as f32);
        Ok(())
    })?;
    let mut out = out.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    out.prune();
    Ok(out)
}
