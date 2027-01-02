//! Radial Blur quality grain: Draft is very grainy, Good has a fine grain, Best is smooth (#30125).

use crate::{Ctx, Image, RadialMethod, RadialQuality, blur};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

/// Deterministic textured RGBA image with overlapping multi-frequency detail across scales.
fn textured_image(w: i32, h: i32) -> Image {
    let bounds = Rect::new(0, 0, w, h);
    let mut img = Image::new(bounds, 4);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let r = 0.5 + 0.25 * (fx * 0.29 + fy * 0.17).sin() + 0.18 * (fx * 0.61 - fy * 0.43).cos() + 0.12 * (fx * 1.13 + fy * 0.89).sin();
            let g = 0.5 + 0.25 * (fx * 0.23 - fy * 0.31).cos() + 0.18 * (fx * 0.53 + fy * 0.71).sin() + 0.12 * (fx * 0.97 - fy * 1.07).cos();
            let b = 0.5 + 0.25 * ((fx + fy) * 0.27).sin() + 0.18 * ((fx - fy) * 0.59).cos() + 0.12 * (fx * 1.27 + fy * 0.79).sin();
            let idx = (y as usize * w as usize + x as usize) * 4;
            img.data[idx] = r.clamp(0.0, 1.0);
            img.data[idx + 1] = g.clamp(0.0, 1.0);
            img.data[idx + 2] = b.clamp(0.0, 1.0);
            img.data[idx + 3] = 1.0;
        }
    }
    img
}

fn run_plan(img: &Image, out: Rect, ctx: &Ctx, amount: f32, method: RadialMethod, quality: RadialQuality) -> Vec<f32> {
    let plan = blur::radial::Plan::for_area(ctx.bounds, amount, method, quality, (0.5, 0.5), out, &Interrupt::NONE).expect("valid plan");
    plan.filter(img, out, ctx, &Interrupt::NONE).expect("filter output")
}

/// RMS difference between two RGBA buffers in 8-bit levels (0..255) over RGB channels.
fn rms_diff_levels(a: &[f32], b: &[f32]) -> f32 {
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            let d = f64::from(pa[c] - pb[c]) * 255.0;
            sum_sq += d * d;
            count += 1;
        }
    }
    (sum_sq / count.max(1) as f64).sqrt() as f32
}

/// Local high-frequency grain: RMS deviation of each interior pixel from its 3x3 neighbourhood mean (in levels of 255).
fn local_grain_levels(buf: &[f32], w: usize, h: usize) -> f32 {
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            for c in 0..3 {
                let mut neigh = 0.0f64;
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let idx = (((y as isize + dy) as usize) * w + ((x as isize + dx) as usize)) * 4 + c;
                        neigh += f64::from(buf[idx]);
                    }
                }
                let mean = neigh / 9.0;
                let center = f64::from(buf[(y * w + x) * 4 + c]);
                let d = (center - mean) * 255.0;
                sum_sq += d * d;
                count += 1;
            }
        }
    }
    (sum_sq / count.max(1) as f64).sqrt() as f32
}

/// Dense continuous-integral reference (256 midpoint samples along the path) so we can isolate
/// pure per-pixel sampling grain without Best's small-n endpoint weighting near the centre.
fn continuous_reference(img: &Image, out: Rect, ctx: &Ctx, amount: f32, method: RadialMethod) -> Vec<f32> {
    let b = ctx.bounds;
    let (cx, cy) = (b.x0 as f32 + b.width() as f32 * 0.5, b.y0 as f32 + b.height() as f32 * 0.5);
    let extent = match method {
        RadialMethod::Spin => amount.to_radians(),
        RadialMethod::Zoom => amount / 250.0,
    };
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let mut res = vec![0.0f32; ow * oh * 4];
    let mut tmp = [0.0f32; 4];
    let samples = 256usize;
    let inv = 1.0 / samples as f32;
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let mut acc = [0.0f32; 4];
            for i in 0..samples {
                let u = (i as f32 + 0.5) * inv;
                let (sx, sy) = match method {
                    RadialMethod::Spin => {
                        let (s, c) = ((u - 0.5) * extent).sin_cos();
                        (cx + dx * c - dy * s, cy + dx * s + dy * c)
                    }
                    RadialMethod::Zoom => {
                        let k = 1.0 + (u - 0.5) * extent;
                        (cx + dx * k, cy + dy * k)
                    }
                };
                img.sample(sx, sy, crate::Edge::Repeat, ctx.bounds, ctx.alpha, &mut tmp);
                for c in 0..4 {
                    acc[c] += tmp[c];
                }
            }
            let dst = &mut res[((y - out.y0) as usize * ow + (x - out.x0) as usize) * 4..][..4];
            for c in 0..4 {
                dst[c] = acc[c] * inv;
            }
        }
    }
    res
}

#[test]
fn draft_is_much_grainier_than_good_and_good_is_grainier_than_best() {
    // Use an outer 100x100 patch of a 1200x1200 textured canvas so every mode/amount (including
    // Zoom 10, whose span is 4% of the radius) has a multi-pixel path where Best is smooth.
    let bounds = Rect::new(0, 0, 1200, 1200);
    let out = Rect::new(980, 550, 1080, 650);
    let src_rect = Rect::new(500, 0, 1200, 1200);
    let mut img = Image::new(src_rect, 4);
    for y in src_rect.y0..src_rect.y1 {
        for x in src_rect.x0..src_rect.x1 {
            let (fx, fy) = (x as f32, y as f32);
            let r = 0.5 + 0.25 * (fx * 0.13 + fy * 0.09).sin() + 0.18 * (fx * 0.27 - fy * 0.19).cos() + 0.12 * (fx * 0.41 + fy * 0.31).sin();
            let g = 0.5 + 0.25 * (fx * 0.11 - fy * 0.15).cos() + 0.18 * (fx * 0.23 + fy * 0.29).sin() + 0.12 * (fx * 0.37 - fy * 0.43).cos();
            let b = 0.5 + 0.25 * ((fx + fy) * 0.12).sin() + 0.18 * ((fx - fy) * 0.25).cos() + 0.12 * (fx * 0.39 + fy * 0.27).sin();
            let idx = ((y - src_rect.y0) as usize * src_rect.width() as usize + (x - src_rect.x0) as usize) * 4;
            img.data[idx] = r.clamp(0.0, 1.0);
            img.data[idx + 1] = g.clamp(0.0, 1.0);
            img.data[idx + 2] = b.clamp(0.0, 1.0);
            img.data[idx + 3] = 1.0;
        }
    }
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        for amount in [10.0f32, 50.0] {
            let draft = run_plan(&img, out, &ctx, amount, method, RadialQuality::Draft);
            let good = run_plan(&img, out, &ctx, amount, method, RadialQuality::Good);
            let best = run_plan(&img, out, &ctx, amount, method, RadialQuality::Best);

            let draft_rms = rms_diff_levels(&draft, &best);
            let good_rms = rms_diff_levels(&good, &best);
            let ratio = draft_rms / good_rms.max(1e-6);

            let draft_grain = local_grain_levels(&draft, out.width() as usize, out.height() as usize);
            let good_grain = local_grain_levels(&good, out.width() as usize, out.height() as usize);
            let best_grain = local_grain_levels(&best, out.width() as usize, out.height() as usize);

            assert!(good_rms > 0.5, "{method:?} {amount}: Good should differ visibly from Best, got {good_rms:.2}");
            assert!(
                (2.0..=6.5).contains(&ratio),
                "{method:?} {amount}: Draft/Good grain ratio expected in 2.0..=6.5 (draft={draft_rms:.2}, good={good_rms:.2}, ratio={ratio:.2})"
            );
            assert!(good_grain > best_grain * 1.5, "{method:?} {amount}: Good ({good_grain:.2}) should be clearly grainier than Best ({best_grain:.2})");
            assert!(draft_grain > good_grain * 1.8, "{method:?} {amount}: Draft ({draft_grain:.2}) should be clearly grainier than Good ({good_grain:.2})");
        }
    }
}

#[test]
fn neighbouring_pixels_vary_independently_without_bands_or_patterns() {
    let (w, h) = (160, 160);
    let bounds = Rect::new(0, 0, w, h);
    let img = textured_image(w, h);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    // A part from the centre to near the corner, as the reference is slow.
    let area = Rect::new(72, 72, 152, 152);
    let (w, h) = (area.width() as usize, area.height() as usize);

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        let reference = continuous_reference(&img, area, &ctx, 50.0, method);
        for quality in [RadialQuality::Draft, RadialQuality::Good] {
            let out = run_plan(&img, area, &ctx, 50.0, method, quality);
            let residual: Vec<f64> = out.as_chunks::<4>().0.iter().zip(reference.as_chunks::<4>().0).map(|(a, b)| f64::from(a[0] - b[0])).collect();
            let mean = residual.iter().sum::<f64>() / residual.len() as f64;
            let var = residual.iter().map(|&r| (r - mean).powi(2)).sum::<f64>() / residual.len() as f64;
            assert!(var > 1e-6, "{method:?} {quality:?}: residual variance too small");

            let (mut cov_h, mut cov_v, mut n_h, mut n_v) = (0.0f64, 0.0f64, 0usize, 0usize);
            for y in 0..h {
                for x in 0..w {
                    let idx = y * w + x;
                    let r0 = residual[idx] - mean;
                    if x + 1 < w {
                        cov_h += r0 * (residual[idx + 1] - mean);
                        n_h += 1;
                    }
                    if y + 1 < h {
                        cov_v += r0 * (residual[idx + w] - mean);
                        n_v += 1;
                    }
                }
            }
            let corr_h = (cov_h / n_h as f64) / var;
            let corr_v = (cov_v / n_v as f64) / var;
            assert!(
                corr_h.abs() < 0.10 && corr_v.abs() < 0.10,
                "{method:?} {quality:?}: neighbouring residuals are correlated (corr_h={corr_h:.3}, corr_v={corr_v:.3})"
            );
        }
    }
}

#[test]
fn all_colour_channels_share_the_same_sample_positions() {
    let (w, h) = (96, 96);
    let bounds = Rect::new(0, 0, w, h);
    let base = textured_image(w, h);
    let mut img = Image::new(bounds, 4);
    for (src, dst) in base.data.as_chunks::<4>().0.iter().zip(img.data.as_chunks_mut::<4>().0) {
        let r = src[0];
        dst[0] = r;
        dst[1] = 0.2 + 0.6 * r;
        dst[2] = 0.9 - 0.5 * r;
        dst[3] = 1.0;
    }
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        for quality in [RadialQuality::Draft, RadialQuality::Good, RadialQuality::Best] {
            let out = run_plan(&img, bounds, &ctx, 50.0, method, quality);
            for (i, px) in out.as_chunks::<4>().0.iter().enumerate() {
                let want_g = 0.2 + 0.6 * px[0];
                let want_b = 0.9 - 0.5 * px[0];
                assert!((px[1] - want_g).abs() < 1e-5 && (px[2] - want_b).abs() < 1e-5, "{method:?} {quality:?} pixel {i}: channels diverged ({px:?})");
            }
        }
    }
}

#[test]
fn sixteen_by_sixteen_block_means_stay_close_to_best() {
    let (w, h) = (192, 192);
    let bounds = Rect::new(0, 0, w, h);
    let img = textured_image(w, h);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        for amount in [10.0f32, 50.0] {
            let best = run_plan(&img, bounds, &ctx, amount, method, RadialQuality::Best);
            for (quality, avg_limit, max_limit) in [(RadialQuality::Good, 0.8f64, 3.0f64), (RadialQuality::Draft, 2.0, 9.0)] {
                let out = run_plan(&img, bounds, &ctx, amount, method, quality);
                let mut sum_abs = 0.0f64;
                let mut max_abs = 0.0f64;
                let mut blocks = 0usize;
                for by in (0..h as usize).step_by(16) {
                    for bx in (0..w as usize).step_by(16) {
                        for c in 0..3 {
                            let (mut m_out, mut m_best) = (0.0f64, 0.0f64);
                            for y in by..by + 16 {
                                for x in bx..bx + 16 {
                                    let idx = (y * w as usize + x) * 4 + c;
                                    m_out += f64::from(out[idx]);
                                    m_best += f64::from(best[idx]);
                                }
                            }
                            let diff = ((m_out - m_best) / 256.0).abs() * 255.0;
                            sum_abs += diff;
                            max_abs = max_abs.max(diff);
                            blocks += 1;
                        }
                    }
                }
                let avg_abs = sum_abs / blocks as f64;
                assert!(
                    avg_abs <= avg_limit && max_abs <= max_limit,
                    "{method:?} {amount} {quality:?}: 16x16 block mean diff avg={avg_abs:.2} (limit {avg_limit}), max={max_abs:.2} (limit {max_limit})"
                );
            }
        }
    }
}

#[test]
fn best_gives_the_same_pixels_as_uniform_sampling() {
    let (w, h) = (64, 64);
    let bounds = Rect::new(0, 0, w, h);
    let img = textured_image(w, h);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        let actual = run_plan(&img, bounds, &ctx, 50.0, method, RadialQuality::Best);
        let fallback = blur::radial(&img, bounds, &ctx, 50.0, method, RadialQuality::Best, (0.5, 0.5));
        assert_eq!(actual, fallback, "{method:?} Best: Plan must match blur::radial");
    }
}

#[test]
fn flat_colour_layer_is_unchanged_and_opaque_layer_stays_opaque() {
    let bounds = Rect::new(0, 0, 64, 64);
    let colour = [0.7, 0.4, 0.2, 1.0];
    let mut img = Image::new(bounds, 4);
    for px in img.data.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&colour);
    }
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        for quality in [RadialQuality::Draft, RadialQuality::Good, RadialQuality::Best] {
            let out = run_plan(&img, bounds, &ctx, 50.0, method, quality);
            for (i, px) in out.as_chunks::<4>().0.iter().enumerate() {
                for c in 0..4 {
                    assert!((px[c] - colour[c]).abs() < 1e-5, "{method:?} {quality:?} pixel {i} ch {c}: got {}", px[c]);
                }
            }
        }
    }
}

#[test]
fn deterministic_tile_invariant_and_prepared_tables_match_sampler() {
    let (w, h) = (67, 53);
    let bounds = Rect::new(-11, -7, -11 + w, -7 + h);
    let img = {
        let mut t = textured_image(w, h);
        t.rect = bounds;
        t
    };
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };

    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        for quality in [RadialQuality::Draft, RadialQuality::Good, RadialQuality::Best] {
            let run1 = run_plan(&img, bounds, &ctx, 40.0, method, quality);
            let run2 = run_plan(&img, bounds, &ctx, 40.0, method, quality);
            let sampler = blur::radial(&img, bounds, &ctx, 40.0, method, quality, (0.5, 0.5));
            assert_eq!(run1, run2, "{method:?} {quality:?}: deterministic across runs");
            assert_eq!(run1, sampler, "{method:?} {quality:?}: prepared tables match blur::radial");

            // Split into irregular tiles and verify bit-identical output.
            let mut tiled = vec![0.0f32; run1.len()];
            let xs = [bounds.x0, bounds.x0 + 13, bounds.x0 + 41, bounds.x1];
            let ys = [bounds.y0, bounds.y0 + 19, bounds.y0 + 37, bounds.y1];
            for wy in ys.windows(2) {
                for wx in xs.windows(2) {
                    let tile = Rect::new(wx[0], wy[0], wx[1], wy[1]);
                    let part = run_plan(&img, tile, &ctx, 40.0, method, quality);
                    let tw = tile.width() as usize * 4;
                    for (row, src_row) in part.chunks_exact(tw).enumerate() {
                        let gy = (tile.y0 - bounds.y0) as usize + row;
                        let gx = (tile.x0 - bounds.x0) as usize * 4;
                        let dst = &mut tiled[(gy * w as usize * 4) + gx..][..tw];
                        dst.copy_from_slice(src_row);
                    }
                }
            }
            assert_eq!(tiled, run1, "{method:?} {quality:?}: tile-invariant");
        }
    }
}
