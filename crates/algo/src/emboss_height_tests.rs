//! Regression tests for Emboss relief width, half-height bilinear sampling,
//! and round-half-toward-128 semantics (#29751).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply_in};

fn rgba8() -> PixelFormat {
    PixelFormat::new(ColorMode::Rgb, SampleType::U8, true)
}

fn make_gray_u8(w: i32, h: i32, f: impl Fn(i32, i32) -> (u8, u8)) -> Surface {
    let r = Rect::new(0, 0, w, h);
    let mut s = Surface::new(rgba8());
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (g, a) = f(x, y);
            let gf = g as f32 / 255.0;
            let af = a as f32 / 255.0;
            data.extend_from_slice(&[gf, gf, gf, af]);
        }
    }
    s.write_region(r, &data);
    s
}

fn pixel_u8(s: &Surface, x: i32, y: i32) -> [u8; 4] {
    let p = s.pixel(x, y);
    [
        (p[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (p[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (p[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (p[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

fn run_emboss(s: &Surface, bounds: Rect, angle: f32, height: f32, amount: f32) -> Surface {
    let params = FilterParams::Emboss { angle, height, amount };
    apply_in(s, &params, bounds, bounds, None, bounds)
}

/// Deterministic grey noise in `96..=160`.
fn noise_level(x: i32, y: i32) -> u8 {
    let h = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
    let h = h ^ (h >> 16);
    96 + (h % 65) as u8
}

/// Round `128 + delta` to the nearest integer in `0..=255`, with exact halves going toward 128.
fn round_half_toward_128(delta: f64) -> u8 {
    let mag = delta.abs();
    let frac = mag - mag.floor();
    let steps = if (frac - 0.5).abs() < 1e-12 { mag.floor() as i32 } else { mag.round() as i32 };
    let signed = if delta < 0.0 { -steps } else { steps };
    (128 + signed).clamp(0, 255) as u8
}

#[test]
fn even_heights_angle_0_match_half_height_difference_exactly() {
    let (w, h) = (48, 12);
    let bounds = Rect::new(0, 0, w, h);
    let src = make_gray_u8(w, h, |x, y| (noise_level(x, y), 255));

    for height in [2, 4, 6, 10, 20] {
        let out = run_emboss(&src, bounds, 0.0, height as f32, 100.0);
        let half = height / 2;
        for y in 0..h {
            for x in 0..w {
                let xp = (x + half).clamp(0, w - 1);
                let xm = (x - half).clamp(0, w - 1);
                let diff = noise_level(xp, y) as i32 - noise_level(xm, y) as i32;
                let expected = (128 + diff).clamp(0, 255) as u8;
                let got = pixel_u8(&out, x, y);
                assert_eq!(got[0], expected, "height={height} at ({x}, {y})");
                assert_eq!(got[1], expected);
                assert_eq!(got[2], expected);
                assert_eq!(got[3], 255);
            }
        }
    }
}

#[test]
fn odd_heights_and_exact_halves_round_toward_128() {
    let (w, h) = (40, 12);
    let bounds = Rect::new(0, 0, w, h);
    let src = make_gray_u8(w, h, |x, y| (noise_level(x, y), 255));

    // Height 1 at amounts 10, 50, 100, 200 (angle 0) and 100 (angle 90).
    for amount in [10.0, 50.0, 100.0, 200.0] {
        let out = run_emboss(&src, bounds, 0.0, 1.0, amount);
        for y in 0..h {
            for x in 0..w {
                let d = noise_level((x + 1).clamp(0, w - 1), y) as i32 - noise_level((x - 1).clamp(0, w - 1), y) as i32;
                let expected = if amount == 100.0 {
                    (128 + d / 2).clamp(0, 255) as u8
                } else if amount == 200.0 {
                    (128 + d).clamp(0, 255) as u8
                } else {
                    round_half_toward_128((amount as f64 / 100.0) * 0.5 * d as f64)
                };
                assert_eq!(pixel_u8(&out, x, y)[0], expected, "h=1 amount={amount} at ({x}, {y}), d={d}");
            }
        }
    }

    // Angle 90, height 1: pixel above (y - 1) minus pixel below (y + 1).
    let out90 = run_emboss(&src, bounds, 90.0, 1.0, 100.0);
    for y in 0..h {
        for x in 0..w {
            let d = noise_level(x, (y - 1).clamp(0, h - 1)) as i32 - noise_level(x, (y + 1).clamp(0, h - 1)) as i32;
            let expected = (128 + d / 2).clamp(0, 255) as u8;
            assert_eq!(pixel_u8(&out90, x, y)[0], expected, "angle=90 h=1 at ({x}, {y}), d={d}");
        }
    }

    // Heights 3 and 5 at angle 0 (amount 100, and height 3 at amount 50).
    for (height, amount) in [(3, 100.0), (3, 50.0), (5, 100.0)] {
        let out = run_emboss(&src, bounds, 0.0, height as f32, amount);
        let lo = height / 2;
        let hi = lo + 1;
        for y in 0..h {
            for x in 0..w {
                let p_avg = 0.5 * (noise_level((x + lo).clamp(0, w - 1), y) as f64 + noise_level((x + hi).clamp(0, w - 1), y) as f64);
                let m_avg = 0.5 * (noise_level((x - lo).clamp(0, w - 1), y) as f64 + noise_level((x - hi).clamp(0, w - 1), y) as f64);
                let expected = round_half_toward_128((amount as f64 / 100.0) * (p_avg - m_avg));
                assert_eq!(pixel_u8(&out, x, y)[0], expected, "h={height} amount={amount} at ({x}, {y})");
            }
        }
    }

    // Explicit odd positive & negative differences at height 1, amount 100.
    for (d, expected) in [(-5i32, 126u8), (-3, 127), (-2, 127), (-1, 128), (0, 128), (1, 128), (2, 129), (3, 129), (5, 130)] {
        let left = 128u8;
        let right = (128 + d) as u8;
        let row_bounds = Rect::new(0, 0, 5, 1);
        let s = make_gray_u8(5, 1, |x, _| {
            let v = match x {
                0 | 1 => left,
                2 => 128,
                _ => right,
            };
            (v, 255)
        });
        let out = run_emboss(&s, row_bounds, 0.0, 1.0, 100.0);
        assert_eq!(pixel_u8(&out, 2, 0)[0], expected, "explicit d={d}");
    }
}

#[test]
fn black_to_white_edge_at_height_2_is_two_pixels_wide() {
    let bounds = Rect::new(0, 0, 20, 4);
    let src = make_gray_u8(20, 4, |x, _| (if x < 10 { 0 } else { 255 }, 255));
    let out = run_emboss(&src, bounds, 0.0, 2.0, 100.0);

    let non_flat: Vec<i32> = (0..20).filter(|&x| pixel_u8(&out, x, 2)[0] != 128).collect();
    assert_eq!(non_flat, vec![9, 10], "edge width must be 2 pixels");
    assert_eq!(pixel_u8(&out, 9, 2)[0], 255);
    assert_eq!(pixel_u8(&out, 10, 2)[0], 255);
}

#[test]
fn slanted_angles_bilinear_weights_match_reference_table_within_tolerance() {
    // Impulse of +100 levels at (cx, cy) on a 128 grey field:
    // the output at (cx - dx, cy - dy) equals 128 + 100 * weight(dx, dy).
    let (w, h) = (17, 17);
    let (cx, cy) = (8, 8);
    let bounds = Rect::new(0, 0, w, h);
    let src = make_gray_u8(w, h, |x, y| (if x == cx && y == cy { 228 } else { 128 }, 255));

    type Weight = ((i32, i32), f64);
    let table: &[(f32, f32, &[Weight])] = &[
        (10.0, 1.0, &[((1, 0), 0.48)]),
        (30.0, 1.0, &[((1, 0), 0.38), ((0, -1), 0.13), ((1, -1), 0.05)]),
        (30.0, 3.0, &[((1, -1), 0.61), ((2, -1), 0.25), ((1, 0), 0.19)]),
        (45.0, 1.0, &[((1, 0), 0.26), ((0, -1), 0.26), ((1, -1), 0.08)]),
        (45.0, 2.0, &[((1, -1), 0.58), ((1, 0), 0.23), ((0, -1), 0.23)]),
        (45.0, 3.0, &[((1, -1), 0.91), ((2, -1), 0.05), ((1, -2), 0.05)]),
        (60.0, 2.0, &[((0, -1), 0.48), ((1, -1), 0.48)]),
        (135.0, 3.0, &[((-1, -1), 0.91), ((-2, -1), 0.05), ((-1, -2), 0.05)]),
        (-150.0, 4.0, &[((-2, 1), 0.73), ((-1, 1), 0.26)]),
    ];

    for &(angle, height, weights) in table {
        let out = run_emboss(&src, bounds, angle, height, 100.0);
        for &((dx, dy), expected_w) in weights {
            let level = pixel_u8(&out, cx - dx, cy - dy)[0] as f64;
            let got_w = (level - 128.0) / 100.0;
            assert!((got_w - expected_w).abs() <= 0.1, "angle={angle} height={height} offset=({dx}, {dy}): got weight {got_w:.3}, expected {expected_w:.2}");
        }
    }

    // At height 1, angle 30 must differ from angle 45.
    let out30 = run_emboss(&src, bounds, 30.0, 1.0, 100.0);
    let out45 = run_emboss(&src, bounds, 45.0, 1.0, 100.0);
    assert_ne!(pixel_u8(&out30, cx - 1, cy)[0], pixel_u8(&out45, cx - 1, cy)[0], "height 1 at angle 30 should not equal angle 45");
}

#[test]
fn border_repeats_edge_flat_stays_128_and_alpha_is_unchanged() {
    let bounds = Rect::new(0, 0, 12, 8);
    // Flat grey with varied alpha across the image.
    let flat_src = make_gray_u8(12, 8, |x, y| (110, ((x * 23 + y * 31) % 256) as u8));
    let flat_out = run_emboss(&flat_src, bounds, 37.0, 5.0, 150.0);
    for y in 0..8 {
        for x in 0..12 {
            let got = pixel_u8(&flat_out, x, y);
            let want_a = ((x * 23 + y * 31) % 256) as u8;
            assert_eq!(got, [128, 128, 128, want_a], "flat pixel at ({x}, {y})");
        }
    }

    // Horizontal ramp: at x = 0 with height 4 (half = 2), x - 2 clamps to x = 0,
    // so diff = I(2) - I(0) rather than I(2) - 0.
    let ramp = make_gray_u8(12, 4, |x, _| (100 + (x as u8) * 10, 200));
    let ramp_out = run_emboss(&ramp, Rect::new(0, 0, 12, 4), 0.0, 4.0, 100.0);
    assert_eq!(pixel_u8(&ramp_out, 0, 2), [148, 148, 148, 200]);
    assert_eq!(pixel_u8(&ramp_out, 11, 2), [148, 148, 148, 200]);
}

/// A grey surface of `depth`: flat 0.5 for `x < 8`, then a ramp of one 16-bit step per pixel
/// (`slope` = +1 rising, -1 falling) starting from 0.5.
fn make_gray_ramp(depth: SampleType, w: i32, h: i32, slope: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..h {
        for x in 0..w {
            let v = 0.5 + (slope * (x - 8).max(0)) as f32 / 65535.0;
            data.extend_from_slice(&[v, v, v, 1.0]);
        }
    }
    s.write_region(Rect::new(0, 0, w, h), &data);
    s
}

#[test]
fn shallow_ramps_keep_their_sign_against_flat_areas_in_16_and_32_bit() {
    let (w, h) = (24, 6);
    let bounds = Rect::new(0, 0, w, h);
    for depth in [SampleType::U16, SampleType::F32] {
        let falling = run_emboss(&make_gray_ramp(depth, w, h, -1), bounds, 0.0, 2.0, 100.0);
        let rising = run_emboss(&make_gray_ramp(depth, w, h, 1), bounds, 0.0, 2.0, 100.0);
        let flat_fall = falling.pixel(2, 3)[0];
        let flat_rise = rising.pixel(2, 3)[0];
        for x in 10..20 {
            let f = falling.pixel(x, 3)[0];
            let r = rising.pixel(x, 3)[0];
            assert!(f < flat_fall, "{depth:?} falling ramp at x={x}: {f} not below flat {flat_fall}");
            assert!(r > flat_rise, "{depth:?} rising ramp at x={x}: {r} not above flat {flat_rise}");
            assert!((f - flat_fall).abs() < 1e-3 && (r - flat_rise).abs() < 1e-3, "{depth:?} x={x}: no jump between flat and ramp ({f}, {r})");
        }
    }
}

#[test]
fn extreme_heights_do_not_overflow_or_panic() {
    let bounds = Rect::new(0, 0, 8, 8);
    let src = make_gray_u8(8, 8, |x, y| (noise_level(x, y), 255));
    let img = crate::Image::read(&src, bounds);
    let ctx = crate::Ctx { mode: ColorMode::Rgb, alpha: true, bounds };
    for height in [1e6_f32, 1e12, f32::MAX, f32::INFINITY, f32::NAN, -10.0] {
        let out = crate::stylize::emboss(&img, bounds, &ctx, 35.0, height, 100.0, SampleType::U8);
        assert_eq!(out.len(), (8 * 8 * 4) as usize);
        assert!(out.iter().all(|v| v.is_finite()), "height={height} produced non-finite output");
    }
}
