//! The pre-#7921 Smart Blur (every neighbour read per channel through `Image::get`) stays as an
//! exact oracle: the offset fast path must give the same bits for every mode, depth and layout.
use super::{BlurQuality, Ctx, Image, MAXC, Rect, SmartBlurMode, native, ncol, smart_blur, unpremul_px, xy};
use photocraft_color::ColorMode;

/// Low's offsets above its dense range, in raster order.
fn expected_low_offsets(r: f32) -> Vec<(i32, i32)> {
    // Keep the expected pairings here so the exact comparison can detect changes to them.
    let expected_y_ranks: [usize; 16] = match r.ceil() as i32 {
        10 => [13, 4, 11, 7, 5, 15, 10, 0, 8, 12, 1, 14, 6, 3, 9, 2],
        13 => [3, 4, 14, 7, 5, 15, 1, 0, 12, 10, 11, 13, 6, 8, 9, 2],
        _ => panic!("no expected Low pairing for radius {r}"),
    };
    let coordinates: [_; 16] = std::array::from_fn(|rank| {
        // Invert the disc's column distribution independently of the production table.
        let target = std::f64::consts::FRAC_PI_2 * (rank as f64 + 0.125) / 16.0;
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..32 {
            let x = f64::midpoint(lo, hi);
            let area = x.asin() + x * (1.0 - x * x).sqrt();
            if area < target {
                lo = x;
            } else {
                hi = x;
            }
        }
        (f64::midpoint(lo, hi) * f64::from(r)).round() as i32
    });
    let mut offs = vec![(0, 0)];
    for (i, j) in expected_y_ranks.into_iter().enumerate() {
        for x in [-coordinates[i], coordinates[i]] {
            for y in [-coordinates[j], coordinates[j]] {
                if (x * x + y * y) as f32 <= r * r + 0.5 {
                    offs.push((x, y));
                }
            }
        }
    }
    offs.sort_unstable_by_key(|&(x, y)| (y, x));
    offs
}

#[allow(clippy::too_many_arguments)]
fn smart_blur_oracle(src: &Image, out: Rect, ctx: &Ctx, radius: f32, threshold: f32, quality: BlurQuality, mode: SmartBlurMode) -> Vec<f32> {
    let n = src.ch;
    let cc = ncol(ctx, n);
    let r = radius.clamp(0.1, 100.0);
    let t = threshold.clamp(0.1, 100.0) / 255.0;
    if mode != SmartBlurMode::Normal {
        let only = mode == SmartBlurMode::EdgeOnly;
        let mut res = if only { src.crop(out) } else { smart_blur_oracle(src, out, ctx, radius, threshold, quality, SmartBlurMode::Normal) };
        let (white, black) = (native(ctx, [1.0, 1.0, 1.0, 1.0]), native(ctx, [0.0, 0.0, 0.0, 1.0]));
        for (i, px) in res.chunks_exact_mut(n).enumerate() {
            let (x, y) = xy(out, i);
            let mut edge = false;
            for (dx, dy) in [(1, 0), (0, 1)] {
                for c in 0..cc {
                    edge |= (src.get(x + dx, y + dy, c) - src.get(x, y, c)).abs() > t;
                }
            }
            for c in 0..cc {
                px[c] = if edge {
                    white[c]
                } else if only {
                    black[c]
                } else {
                    px[c]
                };
            }
        }
        return res;
    }
    let ri = r.ceil() as i32;
    let target = match quality {
        BlurQuality::Low => 4,
        BlurQuality::Medium => 7,
        BlurQuality::High => 12,
    };
    let stride = ((ri + target - 1) / target).max(1);
    let mut offs = Vec::new();
    if quality == BlurQuality::Low && stride > 1 {
        offs = expected_low_offsets(r);
    } else {
        for y in -ri..=ri {
            for x in -ri..=ri {
                if x % stride == 0 && y % stride == 0 && (x * x + y * y) as f32 <= (r * r + 0.5).max(2.0) {
                    offs.push((x, y));
                }
            }
        }
    }
    let mut res = src.crop(out);
    let mut q = [0.0f32; MAXC];
    let mut acc = [0.0f32; MAXC];
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let me: [f32; MAXC] = std::array::from_fn(|c| if c < n { px[c] } else { 0.0 });
        let differs = |q: &[f32]| (0..cc).any(|c| (q[c] - me[c]).abs() > t);
        acc[..n].fill(0.0);
        let mut wsum = 0.0f32;
        for &(dx, dy) in &offs {
            let mix = ((r - 0.1) / 0.9).min(1.0);
            let weight = if dx == 0 && dy == 0 { 1.0 } else { mix / (9.0 - 8.0 * mix) };
            if weight == 0.0 {
                continue;
            }
            for (c, v) in q.iter_mut().enumerate().take(n) {
                *v = src.get(x + dx, y + dy, c);
            }
            if differs(&q[..n]) {
                continue;
            }
            let a = if ctx.alpha { q[n - 1] } else { 1.0 };
            for c in 0..n {
                acc[c] += if ctx.alpha && c < n - 1 { q[c] * a * weight } else { q[c] * weight };
            }
            wsum += weight;
        }
        if wsum > 0.0 {
            for c in 0..n {
                px[c] = acc[c] / wsum;
            }
            unpremul_px(px, ctx.alpha);
            if ctx.alpha {
                px[n - 1] = me[n - 1];
            }
        }
    }
    res
}

/// Flat blocks with small noise, so some neighbours fall within the threshold and some don't.
fn image(rect: Rect, n: usize, alpha: bool) -> Image {
    let w = rect.width() as usize;
    let data = (0..w * rect.height() as usize)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let block = ((x / 5 + y / 7) % 3) as f32 * 0.3;
            (0..n).map(move |c| {
                let noise = ((i * 31 + c * 13) % 17) as f32 / 160.0;
                if alpha && c + 1 == n { [1.0, 0.0, 0.4, 0.75][(x + y) % 4] } else { block + noise }
            })
        })
        .collect();
    Image { rect, ch: n, data }
}

fn exact(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert!(a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()), "{what}: sample {i}: {a} != {b}");
    }
}

#[test]
fn offset_fast_path_matches_the_per_channel_oracle() {
    let win = Rect::new(-7, -4, 24, 25);
    let check = |n: usize, alpha: bool, out: Rect, radius: f32, quality: BlurQuality, sm: SmartBlurMode| {
        let src = image(win, n, alpha);
        let ctx = Ctx { bounds: win, mode: ColorMode::Multichannel, alpha };
        // Low enough to keep some of the noise and reject the rest.
        let threshold = 8.0;
        exact(
            &smart_blur(&src, out, &ctx, radius, threshold, quality, sm),
            &smart_blur_oracle(&src, out, &ctx, radius, threshold, quality, sm),
            &format!("n={n} alpha={alpha} r={radius} {out:?} {quality:?} {sm:?}"),
        );
    };
    let (low, high) = (BlurQuality::Low, BlurQuality::High);
    // The fast path dispatches on the channel count and alpha (`smart_blur`'s `smart_rows` arms, generic code past
    // five); the colour mode reaches it only through the native white and black, which the oracle computes the same
    // way. So every count with and without alpha covers every `smart_rows` arm, whatever the mode is called (#15652).
    // Fractional neighbour weights take the generic code. The edges don't depend on the radius or the quality.
    for n in 1..=MAXC {
        for alpha in [false, true] {
            check(n, alpha, win, 0.5, high, SmartBlurMode::Normal);
            check(n, alpha, win, 3.0, high, SmartBlurMode::Normal);
            check(n, alpha, win, 0.5, high, SmartBlurMode::EdgeOnly);
            check(n, alpha, win, 0.5, high, SmartBlurMode::OverlayEdge);
        }
    }
    // The offsets and the output rectangle don't depend on the channels: one count of the fast path, one past it.
    for (n, alpha) in [(4, true), (6, false)] {
        // Centre only, fractional neighbour weights, unit stride, and a coarse stride for both qualities. At 13 the
        // inner rectangle still has pixels, so coarse offsets exercise the fast path too.
        for (radius, quality) in [(0.1f32, high), (0.5, high), (3.0, high), (13.0, low), (13.0, high)] {
            let ri = radius.ceil() as i32;
            // The usual tile (the window less the halo), the whole window, and one sticking out of it.
            for out in [win.inflate(-ri), win, Rect::new(-12, -9, 10, 8), Rect::EMPTY] {
                check(n, alpha, out, radius, quality, SmartBlurMode::Normal);
            }
        }
        for out in [win.inflate(-1), Rect::new(-12, -9, 10, 8), Rect::EMPTY] {
            check(n, alpha, out, 0.5, high, SmartBlurMode::EdgeOnly);
            check(n, alpha, out, 0.5, high, SmartBlurMode::OverlayEdge);
        }
    }
}

#[test]
fn out_of_window_neighbours_read_as_zero() {
    // A one-pixel window: every neighbour is outside and reads as transparent black, so a black
    // centre averages with all of them and a white one keeps itself.
    let ctx = Ctx { bounds: Rect::new(0, 0, 1, 1), mode: ColorMode::Rgb, alpha: true };
    for v in [0.0, 1.0] {
        let src = Image { rect: Rect::new(0, 0, 1, 1), ch: 4, data: vec![v, v, v, 1.0] };
        let got = smart_blur(&src, src.rect, &ctx, 3.0, 25.0, BlurQuality::High, SmartBlurMode::Normal);
        exact(&got, &smart_blur_oracle(&src, src.rect, &ctx, 3.0, 25.0, BlurQuality::High, SmartBlurMode::Normal), "1 px");
    }
}

#[test]
fn opaque_rgba_retains_ordered_colour_averages_and_alpha() {
    let win = Rect::new(-5, -7, 74, 64);
    let mut src = image(win, 4, true);
    let px = src.data.as_chunks_mut::<4>().0;
    for p in px.iter_mut() {
        p[3] = 1.0;
    }
    let interior = 15 * (win.width() as usize + 1);
    for (i, value) in [-0.0, f32::from_bits(1), -2.0, 3.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY].into_iter().enumerate() {
        px[interior + i][i % 3] = value;
    }
    let ctx = Ctx { bounds: win, mode: ColorMode::Rgb, alpha: true };
    // A full window includes the scalar border, several interior blocks and a short tail.
    // A narrow crop reads its neighbours from both sides of the output rectangle.
    for out in [win, Rect::new(9, 6, 12, 17)] {
        for (radius, quality) in [(12.0, BlurQuality::High), (13.0, BlurQuality::High), (10.0, BlurQuality::Low)] {
            let mode = SmartBlurMode::Normal;
            exact(
                &smart_blur(&src, out, &ctx, radius, 25.0, quality, mode),
                &smart_blur_oracle(&src, out, &ctx, radius, 25.0, quality, mode),
                &format!("opaque RGBA {quality:?} r={radius} {out:?}"),
            );
        }
    }
}

#[test]
fn nan_and_infinite_samples_match_the_oracle() {
    // A NaN difference is never over the threshold, so it is averaged in; an infinite one is.
    let win = Rect::new(0, 0, 24, 20);
    for (n, alpha) in [(3, false), (4, true)] {
        let mut src = image(win, n, alpha);
        for (i, v) in [(5, f32::NAN), (97, f32::INFINITY), (230, f32::NEG_INFINITY), (311, -0.0)] {
            let len = src.data.len();
            src.data[(i * n) % len] = v;
        }
        let ctx = Ctx { bounds: win, mode: ColorMode::Rgb, alpha };
        let out = Rect::new(4, 4, 20, 16);
        for threshold in [8.0, 100.0] {
            exact(
                &smart_blur(&src, out, &ctx, 4.0, threshold, BlurQuality::High, SmartBlurMode::Normal),
                &smart_blur_oracle(&src, out, &ctx, 4.0, threshold, BlurQuality::High, SmartBlurMode::Normal),
                &format!("n={n} t={threshold}"),
            );
        }
    }
}

#[test]
fn smart_blur_apply_matches_the_oracle_at_each_sample_depth() {
    use crate::{FilterParams, apply_in};
    use photocraft_color::{PixelFormat, SampleType};
    use photocraft_raster::Surface;

    // Repeat the edges as in a document. Keep the RGBA window opaque to exercise the
    // block path across a band boundary, with a partial block at the end of each row.
    let bounds = Rect::new(-16, -3, 32, 48);
    let out = Rect::new(-16, -3, 5, 32);
    let radius = 12.0;
    let quality = BlurQuality::High;
    let mode = SmartBlurMode::Normal;
    let params = FilterParams::SmartBlur { radius, threshold: 25.0, quality, mode };
    for alpha in [false, true] {
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha };
        let mut src = image(bounds, if alpha { 4 } else { 3 }, alpha);
        if alpha {
            for p in src.data.as_chunks_mut::<4>().0 {
                p[3] = 1.0;
            }
        }
        for sample in SampleType::ALL {
            let fmt = PixelFormat::new(ColorMode::Rgb, sample, alpha);
            let mut layer = Surface::new(fmt);
            layer.write_region(bounds, &src.data);
            let got = apply_in(&layer, &params, out, bounds, None, bounds);
            let window = Image::read_clamped(&layer, out.inflate(radius as i32), bounds);
            let mut expected = Surface::new(fmt);
            expected.write_region(out, &smart_blur_oracle(&window, out, &ctx, radius, 25.0, quality, mode));
            exact(&got.read_region(out), &expected.read_region(out), &format!("{sample:?} alpha={alpha}"));
        }
    }
}
