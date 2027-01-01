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
    let (ox, oy) = (b.x0 as f32, b.y0 as f32);
    let rot: Vec<(f32, f32)> = (0..cc.max(3)).map(|c| angles[c.min(3)].to_radians().sin_cos()).collect();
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
        let (cx, cy) = (f64::from(rel.0), f64::from(rel.1));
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
