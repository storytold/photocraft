//! Original scalar kernels, kept as independent test oracles.
use super::*;
pub(crate) fn halftone(src: &Image, out: Rect, ctx: &Ctx, max_radius: f32, angles: [f32; 4]) -> Vec<f32> {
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
    let clip = b.intersect(&src.rect);
    if clip.is_empty() {
        return res;
    }
    // Channel value at a point averaged over five taps.
    let value = |x: f32, y: f32, c: usize| -> f32 {
        let d = cell * 0.25;
        let mut acc = 0.0;
        for (dx, dy) in [(0.0, 0.0), (-d, -d), (d, -d), (-d, d), (d, d)] {
            // Clamp to the bounds so cells straddling the edge read real pixels.
            let (ix, iy) = (((x + dx).floor() as i32).clamp(clip.x0, clip.x1 - 1), ((y + dy).floor() as i32).clamp(clip.y0, clip.y1 - 1));
            acc += src.get(ix, iy, c);
        }
        acc / 5.0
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
                    let (dx, dy) = (mu * co - mv * s + ox, mu * s + mv * co + oy);
                    let raw = value(dx, dy, c).clamp(0.0, 1.0);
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
