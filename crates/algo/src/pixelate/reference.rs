//! Original scalar kernels, kept as independent test oracles.
use super::*;
pub(crate) fn halftone(src: &Image, out: Rect, ctx: &Ctx, extent: Rect, max_radius: f32, angles: [f32; 4]) -> Vec<f32> {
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
    // Samples clamp to the bounds within the layer extent: beyond it the source only repeats edges.
    // The caller passes the extent `halftone_extent` finds, which invisible pixels cannot widen.
    let clip = b.intersect(&src.rect).intersect(&extent);
    // Channel value at a point averaged over five taps.
    let value = |x: f32, y: f32, rel: (f32, f32), c: usize| -> f32 {
        let d = cell * 0.25;
        // Screen-relative centre in f64 and a pixel of slack: the coverage test is relative
        // to the origin.
        // `rel` is relative to the centre of the bounds; the coverage test wants the corner.
        let (cx, cy) = (f64::from(rel.0) + 0.5 * f64::from(b.width()), f64::from(rel.1) + 0.5 * f64::from(b.height()));
        let reach = f64::from(rmax) + 1.0;
        // Only a dot that can cover a canvas pixel moves its taps onto the canvas.
        let gap_x = (-cx).max(cx - f64::from(b.width())).max(0.0);
        let gap_y = (-cy).max(cy - f64::from(b.height())).max(0.0);
        let on_canvas = !clip.is_empty() && gap_x.hypot(gap_y) <= reach;
        let mut visible = Vec::with_capacity(5);
        for (dx, dy) in [(0.0, 0.0), (-d, -d), (d, -d), (-d, d), (d, d)] {
            let mut ix = (x + dx).floor() as i32;
            let mut iy = (y + dy).floor() as i32;
            if on_canvas {
                ix = ix.clamp(clip.x0, clip.x1 - 1);
                iy = iy.clamp(clip.y0, clip.y1 - 1);
            }
            if !ctx.alpha || (extent.contains(ix, iy) && src.get(ix, iy, cc) > 0.0) {
                visible.push(src.get(ix, iy, c));
            }
        }
        if visible.is_empty() {
            // Candidates come from the layer extent, which can extend past the screen bounds.
            let (bx, by) = (f64::from(b.x0), f64::from(b.y0));
            let dots =
                Rect::new((bx + cx - reach).floor() as i32, (by + cy - reach).floor() as i32, (bx + cx + reach).ceil() as i32, (by + cy + reach).ceil() as i32)
                    .intersect(&src.rect)
                    .intersect(&extent);
            let closest =
                (dots.y0..dots.y1).flat_map(|iy| (dots.x0..dots.x1).map(move |ix| (ix, iy))).filter(|&(ix, iy)| src.get(ix, iy, cc) > 0.0).min_by(|&a, &b| {
                    let dist = |(ix, iy): (i32, i32)| ((f64::from(ix) + 0.5 - bx - cx) as f32).powi(2) + ((f64::from(iy) + 0.5 - by - cy) as f32).powi(2);
                    dist(a).total_cmp(&dist(b))
                });
            visible.resize(5, closest.map_or(0.0, |(ix, iy)| src.get(ix, iy, c)));
        } else if visible.len() < 5 {
            let mean = visible.iter().copied().map(f64::from).sum::<f64>() / visible.len() as f64;
            visible.resize(5, mean as f32);
        }
        visible.iter().sum::<f32>() / 5.0
    };
    let w = out.width() as usize;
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
                    let raw = value(dx, dy, rel, c).clamp(0.0, 1.0);
                    let ink = if sub { raw } else { 1.0 - raw };
                    // Dot area tracks ink: πr² = ink·cell² until dots touch, then grow to cover the corners.
                    let touch = std::f32::consts::FRAC_PI_4;
                    let r = if ink <= touch {
                        cell * (ink / std::f32::consts::PI).sqrt()
                    } else {
                        cell * (0.5 + (ink - touch) / (1.0 - touch) * (std::f32::consts::FRAC_1_SQRT_2 - 0.5))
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

pub(crate) fn facet(src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    let _ = ctx;
    let n = src.ch;
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    let offsets = [(-2, -2), (-1, -2), (0, -2), (-2, -1), (0, -1), (-2, 0), (-1, 0), (0, 0), (-1, -1)];
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            for c in 0..n {
                // (standard deviation, rounding error bound of it, mean) per window.
                let mut wins = [(0.0f64, 0.0f64, 0.0f32); 9];
                for (wi, &(qx, qy)) in offsets.iter().enumerate() {
                    let mut samples = [0.0f32; 9];
                    let mut k = 0;
                    for yy in y + qy..=y + qy + 2 {
                        for xx in x + qx..=x + qx + 2 {
                            samples[k] = src.get(xx, yy, c);
                            k += 1;
                        }
                    }
                    let first = samples[0];
                    let mut sum = 0.0_f64;
                    let mut peak = 0.0_f64;
                    let mut flat = true;
                    for v in samples {
                        flat &= v == first;
                        sum += f64::from(v);
                        peak = peak.max(f64::from(v).abs());
                    }
                    wins[wi] = if flat {
                        (0.0, 0.0, first)
                    } else {
                        let m = sum / 9.0;
                        let mut ss = 0.0_f64;
                        for v in samples {
                            let d = f64::from(v) - m;
                            ss += d * d;
                        }
                        ((ss / 9.0).sqrt(), peak / 16_777_216.0, m as f32)
                    };
                }
                let ceiling = wins.iter().map(|w| w.0 + w.1).fold(f64::MAX, f64::min);
                let mut best = 0.0f32;
                for &(sd, err, mean) in &wins {
                    if sd - err <= ceiling {
                        best = mean;
                    }
                }
                res.push(best);
            }
        }
    }
    res
}
