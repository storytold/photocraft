//! Pixelate: Color Halftone, Crystallize, Facet, Fragment, Mezzotint, Pointillize.
//!
//! Cell layouts are anchored to the reference bounds and random
//! choices hash document coordinates, so output is independent of tiling.

use photocraft_geom::Rect;

pub(crate) mod cells;
#[cfg(test)]
mod crystallize_antialias_tests;
#[cfg(test)]
mod crystallize_cell_count_tests;
#[cfg(test)]
mod crystallize_edge_cells_tests;
mod facet;
#[cfg(test)]
mod pointillize_antialias_tests;
#[cfg(test)]
mod reference;
mod screen;
#[cfg(test)]
mod tests;

use crate::fxutil::{MAXC, cell_point, native, ncol, subtractive, via_rgb, xy};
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
    let (ox, oy) = (b.x0 as f32 + 0.5 * b.width() as f32, b.y0 as f32 + 0.5 * b.height() as f32);
    // Each axis starts half a diagonal before the centre. Discard whole cells
    // to keep the shift within half a cell of the unshifted grid.
    let half = 0.5 * f64::from(b.width()).hypot(f64::from(b.height()));
    let step = f64::from(cell);
    let shift = (half - (half / step).round() * step) as f32;
    let rot: Vec<(f32, f32)> = (0..cc.max(3)).map(|c| angles[c.min(3)].rem_euclid(360.0).to_radians().sin_cos()).collect();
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
    // `rel` is the dot centre relative to the screen origin, as the coverage test sees it, from the centre of the bounds.
    let value = |x: f32, y: f32, rel: (f32, f32), c: usize| -> f32 {
        let d = cell * 0.25;
        let mut taps = [0.0; 5];
        let mut count = 0;
        // `rel` is relative to the centre of the bounds; the coverage test wants the corner.
        let (cx, cy) = (f64::from(rel.0) + 0.5 * f64::from(b.width()), f64::from(rel.1) + 0.5 * f64::from(b.height()));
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
            let (cu, cv) = (((u + shift) / cell).round(), ((w2 + shift) / cell).round());
            let mut cov: f32 = 0.0;
            for dj in -1..=1 {
                for di in -1..=1 {
                    let (mu, mv) = ((cu + di as f32) * cell - shift, (cv + dj as f32) * cell - shift);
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
/// point and anti-aliased across a 1 px band along cell borders. A point outside the image
/// takes the colour of the nearest pixel inside it.
fn crystallize_direct(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let cell = crystallize_spacing(cell_size);
    let b = ctx.bounds;
    let origin = (b.x0 as f32, b.y0 as f32);
    // Pixels of `out` outside the bounds keep their own value.
    let mut res = src.crop(out);
    let mut c1 = vec![0.0f32; n];
    let mut c2 = vec![0.0f32; n];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if !b.contains(x, y) {
            continue;
        }
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (cx, cy) = (((fx - origin.0) / cell).floor() as i32, ((fy - origin.1) / cell).floor() as i32);
        let mut pts = [(0.0f32, 0.0f32); 9];
        let mut dists = [f32::MAX; 9];
        let mut best_d = f32::MAX;
        let mut best_k = 4usize;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let k = ((dy + 1) * 3 + (dx + 1)) as usize;
                let p = cell_point(cx + dx, cy + dy, cell, seed, origin);
                let d = (p.0 - fx).powi(2) + (p.1 - fy).powi(2);
                pts[k] = p;
                dists[k] = d;
                if d < best_d {
                    best_d = d;
                    best_k = k;
                }
            }
        }
        let p1 = pts[best_k];
        let d1 = dists[best_k];
        let mut best_h = 0.5f32;
        let mut other_k: Option<usize> = None;
        for k in 0..9 {
            if k == best_k {
                continue;
            }
            let h = cells::bisector_distance(p1, pts[k], d1, dists[k]);
            if h < best_h {
                best_h = h;
                other_k = Some(k);
            }
        }
        let (sx1, sy1) = cells::onto(b, p1.0.floor() as i32, p1.1.floor() as i32);
        if !src.rect.contains(sx1, sy1) {
            continue;
        }
        for (c, v) in c1.iter_mut().enumerate() {
            *v = src.get(sx1, sy1, c);
        }
        if let Some(ok) = other_k {
            let p2 = pts[ok];
            let (sx2, sy2) = cells::onto(b, p2.0.floor() as i32, p2.1.floor() as i32);
            if src.rect.contains(sx2, sy2) {
                for (c, v) in c2.iter_mut().enumerate() {
                    *v = src.get(sx2, sy2, c);
                }
                let weight = (0.5 - best_h).clamp(0.0, 0.5);
                cells::mix_cells(px, &c1, &c2, weight, ctx.alpha);
                continue;
            }
        }
        px.copy_from_slice(&c1);
    }
    res
}

/// Facet: for each channel independently, takes the mean of the lowest-variance
/// 3×3 window among the nine 3×3 windows containing the pixel (centred window
/// wins ties; otherwise later in reading order).
pub(crate) fn facet(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    facet::run(src, out, ctx).unwrap_or_else(|| facet_direct(src, out))
}

fn facet_direct(src: &Image, out: Rect) -> Vec<f32> {
    let n = src.ch;
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            for c in 0..n {
                let stats = facet::WINDOW_OFFSETS.map(|(qx, qy)| {
                    let mut samples = [0.0f32; 9];
                    let mut k = 0;
                    for yy in y + qy..=y + qy + 2 {
                        for xx in x + qx..=x + qx + 2 {
                            samples[k] = src.get(xx, yy, c);
                            k += 1;
                        }
                    }
                    facet::window_stats(samples)
                });
                res.push(facet::pick_window(stats));
            }
        }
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
pub(crate) fn mezzo_threshold(kind: MezzotintType, x: i32, y: i32, c: u32, seed: u32) -> f32 {
    let lines = |len: i32| {
        let phase = (hash01(0, y, c + 40, seed) * len as f32) as i32;
        hash01((x + phase).div_euclid(len), y, c, seed)
    };
    let strokes = |len: i32| {
        let by = y.div_euclid(3);
        let phase = (hash01(0, by, c + 50, seed) * len as f32) as i32;
        // Widened so `x + phase` cannot overflow near the coordinate limit; `len >= 3`, so the cell index fits in `i32`.
        let bx = (i64::from(x) + i64::from(phase)).div_euclid(i64::from(len)) as i32;
        let cell = hash01(bx, by, c + 60, seed);
        let row = hash01(bx, y, c + 70, seed);
        // The blend of two uniforms is trapezoid-distributed; its CDF maps it back to a uniform threshold, so the
        // tone response matches the other patterns while the cell/row correlation is kept.
        let s = 0.6 * cell + 0.4 * row;
        if s < 0.4 {
            s * s / 0.48
        } else if s < 0.6 {
            (2.0 * s - 0.4) / 1.2
        } else {
            // Keep the threshold below 1.0 even when subtraction rounds up, so a pure-white channel stays white.
            (1.0 - (1.0 - s) * (1.0 - s) / 0.48).min(1.0_f32.next_down())
        }
    };
    match kind {
        MezzotintType::FineDots => hash01(x, y, c, seed),
        MezzotintType::MediumDots => hash01(x.div_euclid(2), y.div_euclid(2), c, seed),
        MezzotintType::GrainyDots => 0.5 * hash01(x, y, c, seed) + 0.5 * hash01(x.div_euclid(3), y.div_euclid(3), c + 7, seed),
        MezzotintType::CoarseDots => hash01(x.div_euclid(3), y.div_euclid(3), c, seed),
        MezzotintType::ShortLines => lines(6),
        MezzotintType::MediumLines => lines(14),
        MezzotintType::LongLines => lines(32),
        MezzotintType::ShortStrokes => strokes(3),
        MezzotintType::MediumStrokes => strokes(5),
        MezzotintType::LongStrokes => strokes(9),
    }
}

/// Mezzotint: every colour channel is thresholded against a random pattern,
/// giving pure channel values (fully saturated dots/lines in colour images).
pub(crate) fn mezzotint(src: &Image, out: Rect, ctx: &Ctx, kind: MezzotintType, seed: u32) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let lab = via_rgb(ctx);
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        if lab {
            // Lab thresholds L, a and b directly to their two stored extremes using one shared value (#30873).
            let t = mezzo_threshold(kind, x, y, 0, seed);
            for v in px.iter_mut().take(cc) {
                *v = if *v > t { 1.0 } else { 0.0 };
            }
        } else {
            for (k, v) in px.iter_mut().enumerate().take(cc) {
                *v = if *v > mezzo_threshold(kind, x, y, k as u32, seed) { 1.0 } else { 0.0 };
            }
        }
    }
    res
}

/// Sampled colour of dot `cell` centred at `center` with its per-dot brightness jitter.
fn pointillize_dot_color(src: &Image, ctx: &Ctx, cell: (i32, i32), center: (f32, f32), seed: u32, out: &mut [f32; MAXC]) {
    let n = src.ch;
    let (sx, sy) = (center.0.floor() as i32, center.1.floor() as i32);
    for (c, d) in out.iter_mut().enumerate().take(n) {
        *d = src.get(sx, sy, c);
    }
    let j = (hash01(cell.0, cell.1, 17, seed) - 0.5) * 0.08;
    let cc = ncol(ctx, n);
    let sub = subtractive(ctx);
    for d in out.iter_mut().take(cc) {
        *d = (*d + if sub { -j } else { j }).clamp(0.0, 1.0);
    }
}

/// Weight of the winning dot's colour where a runner-up dot (`second` deep, still reaching the pixel) meets it
/// within 1 px of depth; `None` when the winner's colour stays as it is. The runner-up's share is the depth-based
/// share times the ratio of its antialiased coverage to the winner's. So it fades to zero where the runner-up stops
/// covering the pixel (depth -0.5), is one half at equal depth however far the two cover it (no step where they
/// swap places), and is the depth-based share where both fully cover it.
fn dot_blend_weight(depth: f32, second: f32) -> Option<f32> {
    if second <= -0.5 || depth - second >= 1.0 {
        return None;
    }
    let w = (0.5 + 0.5 * (depth - second)).clamp(0.5, 1.0);
    let coverage = |d: f32| (d + 0.5).clamp(0.0, 1.0);
    // `depth >= second > -0.5`, so the winner's coverage is never zero.
    let ratio = coverage(second) / coverage(depth);
    Some(if ratio >= 1.0 { w } else { w + (1.0 - w) * (1.0 - ratio) })
}

/// Mix the colour `other` into `win` with weight `w` on `win`. Samples with different alpha (the last channel
/// when `alpha`) weigh each colour by its alpha, so the hidden colour of a transparent dot never tints the
/// visible one; the alpha itself mixes linearly. Equal alpha mixes the channels straight.
fn mix_dot_colors(win: &mut [f32], other: &[f32], w: f32, alpha: bool) {
    let n = win.len().min(other.len());
    let straight = |a: f32, b: f32| b + (a - b) * w;
    if alpha && n > 0 && win[n - 1] != other[n - 1] {
        let (wa, oa) = (win[n - 1], other[n - 1]);
        let (weight_win, weight_other) = (wa * w, oa * (1.0 - w));
        let mixed = weight_win + weight_other;
        for c in 0..n - 1 {
            win[c] = if mixed > 0.0 { (win[c] * weight_win + other[c] * weight_other) / mixed } else { straight(win[c], other[c]) };
        }
        win[n - 1] = straight(wa, oa);
        return;
    }
    for c in 0..n {
        win[c] = straight(win[c], other[c]);
    }
}

/// Finish a Pointillize pixel in `canvas`: mix the runner-up (its colour and the winner's weight) into the winning
/// dot's colour `dot`, then lay that over the canvas with the winner's antialiased coverage. Both mixes weigh colours
/// by alpha, so the pixel has no colour step where the runner-up stops reaching it, even under a transparent winner.
fn lay_dot(canvas: &mut [f32], dot: &mut [f32], depth: f32, runner: Option<(&[f32], f32)>, alpha: bool) {
    if let Some((other, w)) = runner {
        mix_dot_colors(dot, other, w, alpha);
    }
    mix_dot_colors(dot, canvas, (depth + 0.5).clamp(0.0, 1.0), alpha);
    canvas.copy_from_slice(dot);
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
    let mut dot2 = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let (cx, cy) = (((fx - origin.0) / cell).floor() as i32, ((fy - origin.1) / cell).floor() as i32);
        // Track the deepest and runner-up dots so touching dot borders anti-alias over ~1 px.
        let mut best: Option<(f32, i32, i32, f32, f32)> = None;
        let mut second: Option<(f32, i32, i32, f32, f32)> = None;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (gx, gy) = (cx + dx, cy + dy);
                let (px0, py0) = cell_point(gx, gy, cell, seed, origin);
                let rad = cell * (0.45 + 0.35 * hash01(gx, gy, 13, seed));
                let d = ((px0 - fx).powi(2) + (py0 - fy).powi(2)).sqrt();
                let depth = rad - d;
                if depth > -0.5 {
                    if best.is_none_or(|bb| depth > bb.0) {
                        second = best;
                        best = Some((depth, gx, gy, px0, py0));
                    } else if second.is_none_or(|sb| depth > sb.0) {
                        second = Some((depth, gx, gy, px0, py0));
                    }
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
            pointillize_dot_color(src, ctx, (gx, gy), (px0, py0), seed, &mut dot);
            let mut runner = None;
            if let Some((d2, gx2, gy2, px2, py2)) = second
                && let Some(w) = dot_blend_weight(depth, d2)
            {
                pointillize_dot_color(src, ctx, (gx2, gy2), (px2, py2), seed, &mut dot2);
                runner = Some((&dot2[..n], w));
            }
            lay_dot(&mut canvas[..n], &mut dot[..n], depth, runner, ctx.alpha);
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
