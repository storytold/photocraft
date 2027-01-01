//! Pixelate: Color Halftone, Crystallize, Facet, Fragment, Mezzotint, Pointillize.
//!
//! Cell layouts are anchored at the reference bounds' origin and random
//! choices hash document coordinates, so output is independent of tiling.

use photocraft_geom::Rect;

pub(crate) mod cells;
#[cfg(test)]
mod crystallize_cell_count_tests;
#[cfg(test)]
mod crystallize_edge_cells_tests;
mod facet;
#[cfg(test)]
mod reference;
mod screen;
#[cfg(test)]
mod tests;

use crate::fxutil::{MAXC, cell_point, luma, native, ncol, rgba, set_rgba, subtractive, via_rgb, xy};
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, MezzotintType};

/// The part of a layer's `extent` that Color Halftone reads and clamps to. On a layer whose
/// untouched pixels are clear, that is the bounds of the pixels that are not clear: `extent` also
/// covers pixels that are invisible but differ from the default (the engine builds it from the
/// layer's content bounds), and those must not move where samples clamp. Any other layer keeps
/// `extent`.
pub(crate) fn halftone_extent(surface: &photocraft_raster::Surface, extent: Rect) -> Rect {
    if surface.default_is_clear() { extent.intersect(&surface.covered_bounds()) } else { extent }
}

/// [`halftone_extent`] for a Color Halftone run over a layer with an `extent`; `None` for any other
/// filter, which has no use for it, so they never pay for the scan.
pub(crate) fn halftone_extent_for(params: &crate::FilterParams, surface: &photocraft_raster::Surface, extent: Option<Rect>) -> Option<Rect> {
    match params {
        crate::FilterParams::ColorHalftone { .. } => extent.map(|e| halftone_extent(surface, e)),
        _ => None,
    }
}

/// Colour Halftone: each channel is screened at its own angle into dots
/// whose area follows the channel's ink (1 − value in additive models, and in Lab, whose L, a and
/// b are screened as they are: #27350).
/// A dot that can cover a canvas pixel takes its five samples from the canvas (within the layer
/// `extent`, whose edge pixels stand in for bounds beyond it); one wholly off it takes them where
/// it is. With alpha, the samples and the fallback read only real source pixels
/// within `extent`, including off-canvas pixels. The engine passes [`halftone_extent`], so where
/// samples clamp never depends on the colours of invisible pixels.
pub(crate) fn color_halftone(src: &Image, out: Rect, ctx: &Ctx, extent: Rect, max_radius: f32, angles: [f32; 4]) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let rmax = max_radius.max(1.0);
    // Cell side such that a full-size dot just covers the cell's corners.
    let cell = rmax * std::f32::consts::SQRT_2;
    let sub = subtractive(ctx);
    let mut res = src.crop(out);
    let b = ctx.bounds;
    let (ox, oy) = (b.x0 as f32, b.y0 as f32);
    let rot: Vec<(f32, f32)> = (0..cc.max(3)).map(|c| angles[c.min(3)].to_radians().sin_cos()).collect();
    if b.is_empty() {
        return res;
    }
    // The source tile can include repeated edge pixels beyond the layer extent.
    let layer = src.rect.intersect(&extent);
    // Where clamped samples land: the bounds can reach past the extent (a selection past the
    // canvas), and clamping to the extent's edge reads the same value as the repeated edge pixel.
    // A layer with alpha gets an extent that invisible pixels cannot widen (`halftone_extent`).
    // Empty when the source tile misses the canvas: it can still hold off-canvas layer pixels.
    let clip = b.intersect(&layer);
    // Channel value at a point averaged over five taps.
    // `rel` is the dot centre relative to the screen origin, as the coverage test sees it.
    let value = |x: f32, y: f32, rel: (f32, f32), c: usize| -> f32 {
        let d = cell * 0.25;
        let mut taps = [0.0; 5];
        let mut count = 0;
        let (cx, cy) = (f64::from(rel.0), f64::from(rel.1));
        // How far a dot's coverage goes, with a pixel of slack for the antialiased edge.
        let reach = f64::from(rmax) + 1.0;
        let gap = |v: f64, len: u32| (-v).max(v - f64::from(len)).max(0.0);
        // Every tile with a pixel under such a dot also holds the canvas pixels its samples
        // clamp to. A dot farther off must not clamp: only some tiles reach the canvas.
        let on_canvas = !clip.is_empty() && gap(cx, b.width()).hypot(gap(cy, b.height())) <= reach;
        for (dx, dy) in [(0.0, 0.0), (-d, -d), (d, -d), (-d, d), (d, d)] {
            let (mut ix, mut iy) = ((x + dx).floor() as i32, (y + dy).floor() as i32);
            if on_canvas {
                // Clamp to the bounds so cells straddling the edge read real pixels.
                (ix, iy) = (ix.clamp(clip.x0, clip.x1 - 1), iy.clamp(clip.y0, clip.y1 - 1));
            }
            if !ctx.alpha || (layer.contains(ix, iy) && src.get(ix, iy, cc) > 0.0) {
                taps[count] = src.get(ix, iy, c);
                count += 1;
            }
        }
        if count == 0 {
            // Even a dot with no visible taps can reach a thin shape. Find the nearest
            // visible pixel in its footprint, independently of which tile asked first.
            let mut best = f32::INFINITY;
            let mut nearest = 0.0;
            // The footprint is built from the screen-relative centre in f64, so adding a large
            // origin in f32 cannot drop a covered pixel.
            let (bx, by) = (f64::from(b.x0), f64::from(b.y0));
            let footprint =
                Rect::new((bx + cx - reach).floor() as i32, (by + cy - reach).floor() as i32, (bx + cx + reach).ceil() as i32, (by + cy + reach).ceil() as i32)
                    .intersect(&layer);
            for iy in footprint.y0..footprint.y1 {
                for ix in footprint.x0..footprint.x1 {
                    if src.get(ix, iy, cc) > 0.0 {
                        let distance = ((f64::from(ix) + 0.5 - bx - cx) as f32).powi(2) + ((f64::from(iy) + 0.5 - by - cy) as f32).powi(2);
                        if distance < best {
                            best = distance;
                            nearest = src.get(ix, iy, c);
                        }
                    }
                }
            }
            taps.fill(nearest);
        } else if count < taps.len() {
            // Fill the missing taps with the visible mean. Keep the five-term sum below
            // so a flat colour rounds exactly as it would on a fully opaque layer.
            let mean = taps[..count].iter().map(|&v| f64::from(v)).sum::<f64>() / count as f64;
            taps[count..].fill(mean as f32);
        }
        taps.iter().sum::<f32>() / 5.0
    };
    let w = out.width() as usize;
    // Keep cache metadata on the stack; only the optional, bounded tables allocate.
    let mut screens: [Option<screen::Screen>; MAXC] = std::array::from_fn(|c| {
        if c >= cc {
            return None;
        }
        let &(s, co) = rot.get(c)?;
        screen::Screen::new(out, (ox, oy), (s, co), cell)
    });
    let mut vals = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = (out.x0 + (i % w) as i32, out.y0 + (i / w) as i32);
        let (fx, fy) = (x as f32 + 0.5 - ox, y as f32 + 0.5 - oy);
        for (c, v) in vals.iter_mut().enumerate().take(cc) {
            let (s, co) = rot[c];
            // Rotate into screen space.
            let (u, w2) = (fx * co + fy * s, -fx * s + fy * co);
            let (cu, cv) = ((u / cell).floor(), (w2 / cell).floor());
            let mut cov: f32 = 0.0;
            for dj in -1..=1 {
                for di in -1..=1 {
                    let (mu, mv) = ((cu + di as f32 + 0.5) * cell, (cv + dj as f32 + 0.5) * cell);
                    let d = ((u - mu).powi(2) + (w2 - mv).powi(2)).sqrt();
                    if d >= rmax + 0.5 {
                        continue;
                    }
                    // Back to document space to read the cell's value.
                    let rel = (mu * co - mv * s, mu * s + mv * co);
                    let (dx, dy) = (rel.0 + ox, rel.1 + oy);
                    // The five source taps and ink-to-radius mapping depend only on
                    // the screen cell, not on the output pixel inside that cell.
                    let radius = || {
                        let raw = value(dx, dy, rel, c).clamp(0.0, 1.0);
                        let ink = if sub { raw } else { 1.0 - raw };
                        let touch = std::f32::consts::FRAC_PI_4;
                        if ink <= touch {
                            cell * (ink / std::f32::consts::PI).sqrt()
                        } else {
                            cell * (0.5 + (ink - touch) / (1.0 - touch) * (std::f32::consts::FRAC_1_SQRT_2 - 0.5))
                        }
                    };
                    let r = match screens.get_mut(c).and_then(Option::as_mut) {
                        Some(screen) => screen.radius(cu + di as f32, cv + dj as f32, radius),
                        None => radius(),
                    };
                    // Tiny dots cannot cover more than their own area.
                    cov = cov.max((r - d + 0.5).clamp(0.0, 1.0).min(std::f32::consts::PI * r * r));
                }
            }
            *v = if sub { cov } else { 1.0 - cov };
        }
        px[..cc].copy_from_slice(&vals[..cc]);
    }
    res
}

/// Spacing of Crystallize's point grid for a Cell Size. One point per Cell Size square makes
/// cells far larger than the setting suggests, so the grid is tighter (about twice as many
/// cells), but never below the 2 px the kernels support.
fn crystallize_spacing(cell_size: f32) -> f32 {
    (cell_size * 0.7).max(2.0)
}

/// Crystallize: Voronoi cells around jittered points, each filled with the colour at its
/// point. Cells stay solid, so a black-and-white image (a layer mask
/// being distressed) keeps hard edges and its weight instead of greying where cells straddle
/// an edge. A point outside the image takes the colour of the nearest pixel inside it.
fn crystallize_direct(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let cell = crystallize_spacing(cell_size);
    let b = ctx.bounds;
    let origin = (b.x0 as f32, b.y0 as f32);
    let owner = |x: i32, y: i32| -> (i32, i32) {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (cx, cy) = (((fx - origin.0) / cell).floor() as i32, ((fy - origin.1) / cell).floor() as i32);
        let mut best = (f32::MAX, (cx, cy));
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (px, py) = cell_point(cx + dx, cy + dy, cell, seed, origin);
                let d = (px - fx).powi(2) + (py - fy).powi(2);
                if d < best.0 {
                    best = (d, (cx + dx, cy + dy));
                }
            }
        }
        best.1
    };
    // Pixels of `out` outside the bounds keep their own value.
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if !b.contains(x, y) {
            continue;
        }
        let (cx, cy) = owner(x, y);
        let (sx, sy) = cell_point(cx, cy, cell, seed, origin);
        let (sx, sy) = cells::onto(b, sx.floor() as i32, sy.floor() as i32);
        if src.rect.contains(sx, sy) {
            for (c, v) in px.iter_mut().enumerate() {
                *v = src.get(sx, sy, c);
            }
        }
    }
    res
}

/// Facet: a Kuwahara filter (radius 2) — each pixel takes the mean of the
/// least-varied of its four overlapping quadrants, clumping similar colours
/// into flat facets while keeping edges.
pub(crate) fn facet(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    facet::run(src, out, ctx).unwrap_or_else(|| facet_direct(src, out, ctx))
}

fn facet_direct(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let r = 2i32;
    let mut res = src.crop(out);
    let mut tmp = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let mut best = (f32::MAX, [0.0f32; MAXC]);
        for (qx, qy) in [(-r, -r), (0, -r), (-r, 0), (0, 0)] {
            let mut sum = [0.0f32; MAXC];
            let (mut s, mut s2) = (0.0f32, 0.0f32);
            for yy in y + qy..=y + qy + r {
                for xx in x + qx..=x + qx + r {
                    for (c, t) in tmp.iter_mut().enumerate().take(n) {
                        *t = src.get(xx, yy, c);
                        sum[c] += *t;
                    }
                    let l = luma(ctx, &tmp[..n]);
                    s += l;
                    s2 += l * l;
                }
            }
            let cnt = ((r + 1) * (r + 1)) as f32;
            let var = s2 / cnt - (s / cnt).powi(2);
            if var < best.0 {
                for v in sum.iter_mut() {
                    *v /= cnt;
                }
                best = (var, sum);
            }
        }
        px.copy_from_slice(&best.1[..n]);
    }
    res
}

/// Fragment: the average of four copies offset by 4 px on the diagonals; the pixel itself does not count.
pub(crate) fn fragment(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let n = src.ch;
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    let mut acc = [0.0f32; MAXC];
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            acc[..n].fill(0.0);
            for (dx, dy) in [(-4, -4), (4, -4), (-4, 4), (4, 4)] {
                let a = if ctx.alpha { src.get(x + dx, y + dy, n - 1) } else { 1.0 };
                for (c, v) in acc.iter_mut().enumerate().take(n) {
                    let s = src.get(x + dx, y + dy, c);
                    *v += if ctx.alpha && c < n - 1 { s * a } else { s } * 0.25;
                }
            }
            crate::fxutil::unpremul_px(&mut acc[..n], ctx.alpha);
            res.extend_from_slice(&acc[..n]);
        }
    }
    res
}

/// Random threshold for Mezzotint pattern `kind` at a pixel.
fn mezzo_threshold(kind: MezzotintType, x: i32, y: i32, c: u32, seed: u32) -> f32 {
    let lines = |len: i32| {
        let phase = (hash01(0, y, c + 40, seed) * len as f32) as i32;
        hash01((x + phase).div_euclid(len), y, c, seed)
    };
    let strokes = |len: i32| {
        let d = x - y;
        let phase = (hash01(d, 0, c + 50, seed) * len as f32) as i32;
        hash01((x + y + phase).div_euclid(len), d, c + 60, seed)
    };
    match kind {
        MezzotintType::FineDots => hash01(x, y, c, seed),
        MezzotintType::MediumDots => hash01(x.div_euclid(2), y.div_euclid(2), c, seed),
        MezzotintType::GrainyDots => 0.5 * hash01(x, y, c, seed) + 0.5 * hash01(x.div_euclid(3), y.div_euclid(3), c + 7, seed),
        MezzotintType::CoarseDots => hash01(x.div_euclid(3), y.div_euclid(3), c, seed),
        MezzotintType::ShortLines => lines(6),
        MezzotintType::MediumLines => lines(14),
        MezzotintType::LongLines => lines(32),
        MezzotintType::ShortStrokes => strokes(5),
        MezzotintType::MediumStrokes => strokes(10),
        MezzotintType::LongStrokes => strokes(20),
    }
}

/// Mezzotint: every colour channel is thresholded against a random pattern,
/// giving pure channel values (fully saturated dots/lines in colour images).
pub(crate) fn mezzotint(src: &Image, out: Rect, ctx: &Ctx, kind: MezzotintType, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let rgb = via_rgb(ctx);
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if rgb {
            let mut c = rgba(ctx, px);
            for (k, v) in c.iter_mut().enumerate().take(3) {
                *v = if *v > mezzo_threshold(kind, x, y, k as u32, seed) { 1.0 } else { 0.0 };
            }
            set_rgba(ctx, px, c);
        } else {
            for (k, v) in px.iter_mut().enumerate().take(cc) {
                *v = if *v > mezzo_threshold(kind, x, y, k as u32, seed) { 1.0 } else { 0.0 };
            }
        }
    }
    res
}

/// Pointillize: randomly sized dots, coloured from the image at their centre,
/// on a canvas of the background colour.
fn pointillize_direct(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32, background: [f32; 4]) -> Vec<f32> {
    let n = src.ch;
    let cell = cell_size.max(2.0);
    let b = ctx.bounds;
    let origin = (b.x0 as f32, b.y0 as f32);
    let bg = native(ctx, background);
    let mut res = src.crop(out);
    let mut dot = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (cx, cy) = (((fx - origin.0) / cell).floor() as i32, ((fy - origin.1) / cell).floor() as i32);
        // The dot whose edge the pixel is deepest inside wins.
        let mut best: Option<(f32, i32, i32, f32, f32)> = None;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (gx, gy) = (cx + dx, cy + dy);
                let (px0, py0) = cell_point(gx, gy, cell, seed, origin);
                let rad = cell * (0.45 + 0.35 * hash01(gx, gy, 13, seed));
                let d = ((px0 - fx).powi(2) + (py0 - fy).powi(2)).sqrt();
                let depth = rad - d;
                if depth > -0.5 && best.is_none_or(|bb| depth > bb.0) {
                    best = Some((depth, gx, gy, px0, py0));
                }
            }
        }
        let a_orig = if ctx.alpha { px[n - 1] } else { 1.0 };
        // Canvas first, then the dot over it with an anti-aliased edge.
        let mut canvas = [0.0f32; MAXC];
        canvas[..n].copy_from_slice(&bg[..n]);
        if ctx.alpha {
            canvas[n - 1] = a_orig.max(bg[n - 1].min(1.0));
        }
        if let Some((depth, gx, gy, px0, py0)) = best {
            let (sx, sy) = (px0.floor() as i32, py0.floor() as i32);
            for (c, d) in dot.iter_mut().enumerate().take(n) {
                *d = src.get(sx, sy, c);
            }
            // Slight per-dot brightness jitter, as in pointillist strokes.
            let j = (hash01(gx, gy, 17, seed) - 0.5) * 0.08;
            let cc = ncol(ctx, n);
            let sub = subtractive(ctx);
            for d in dot.iter_mut().take(cc) {
                *d = (*d + if sub { -j } else { j }).clamp(0.0, 1.0);
            }
            let k = (depth + 0.5).clamp(0.0, 1.0);
            for c in 0..n {
                canvas[c] += (dot[c] - canvas[c]) * k;
            }
        }
        px.copy_from_slice(&canvas[..n]);
    }
    res
}

pub(crate) fn crystallize(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32) -> Vec<f32> {
    cells::crystallize(src, out, ctx, cell_size, seed).unwrap_or_else(|| crystallize_direct(src, out, ctx, cell_size, seed))
}

pub(crate) fn pointillize(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32, background: [f32; 4]) -> Vec<f32> {
    cells::pointillize(src, out, ctx, cell_size, seed, background).unwrap_or_else(|| pointillize_direct(src, out, ctx, cell_size, seed, background))
}
