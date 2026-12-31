//! Smart Sharpen's Use Legacy and More Accurate (#32024): the measured edges of the older variant, and what holds for
//! every setting.

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_geom::Rect;

use crate::image::Image;
use crate::smart_sharpen_tones_tests::{CANVAS, DEPTHS, across, assert_row, edge, sharpened};
use crate::{Ctx, FilterParams, Halo, SharpenBlur, SharpenFade, SharpenOptions, apply_tiled, kernel};

fn legacy(more_accurate: bool) -> SharpenOptions {
    SharpenOptions { legacy: true, more_accurate, ..SharpenOptions::default() }
}

fn smart(blur: SharpenBlur, amount: f32, radius: f32, reduce_noise: f32, options: SharpenOptions) -> FilterParams {
    FilterParams::SmartSharpenRemove { amount, radius, reduce_noise, blur, angle: 0.0, options }
}

/// The settings the edges were measured with: 100 %, 3 px.
fn measured(blur: SharpenBlur, options: SharpenOptions) -> FilterParams {
    smart(blur, 100.0, 3.0, 0.0, options)
}

#[test]
fn legacy_lens_blur_meets_the_measured_edges() {
    let p = measured(SharpenBlur::Lens, legacy(false));
    assert_row(&p, 64.0, 192.0, 6, &[64.0, 64.0, 64.0, 53.0, 34.0, 12.0, 244.0, 222.0, 203.0, 192.0]);
    assert_row(&p, 20.0, 60.0, 6, &[20.0, 20.0, 20.0, 17.0, 11.0, 4.0, 76.0, 69.0, 63.0, 60.0]);
}

#[test]
fn more_accurate_lens_blur_meets_the_measured_edges() {
    let p = measured(SharpenBlur::Lens, legacy(true));
    assert_row(&p, 64.0, 192.0, 6, &[64.0, 68.0, 74.0, 53.0, 13.0, 0.0, 255.0, 243.0, 203.0, 182.0, 188.0, 192.0, 192.0]);
    assert_row(&p, 20.0, 60.0, 6, &[20.0, 21.0, 23.0, 16.0, 4.0, 0.0, 90.0, 75.0, 63.0, 57.0, 59.0, 60.0, 60.0]);
}

/// The older variant removing a Gaussian blur is the Gaussian filter PhotoCraft had before the menu (#32020 says so):
/// the measured rows, and the same pixels as that filter without Reduce Noise.
#[test]
fn legacy_gaussian_blur_meets_the_measured_edges() {
    let p = measured(SharpenBlur::Gaussian, legacy(false));
    assert_row(&p, 64.0, 192.0, 6, &[60.0, 56.0, 49.0, 38.0, 24.0, 8.0, 248.0, 232.0, 218.0, 207.0, 200.0, 196.0, 193.0]);
    assert_row(&p, 20.0, 60.0, 6, &[19.0, 18.0, 15.0, 12.0, 8.0, 3.0, 77.0, 72.0, 68.0, 65.0, 62.0, 61.0, 60.0]);
    let plain = FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 };
    for depth in DEPTHS {
        let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
        assert!(sharpened(fmt, 64.0, 192.0, &p).read_region(CANVAS) == sharpened(fmt, 64.0, 192.0, &plain).read_region(CANVAS), "{depth:?}");
    }
}

/// A picture with detail in every direction, values between 0.2 and 0.8, and faint noise in its flat parts.
fn scene(rect: Rect, n: usize, alpha: bool) -> Image {
    let mut img = Image::new(rect, n);
    for (i, px) in img.data.chunks_exact_mut(n).enumerate() {
        let (x, y) = (rect.x0 + (i % rect.width() as usize) as i32, rect.y0 + (i / rect.width() as usize) as i32);
        for (c, v) in px.iter_mut().enumerate() {
            let checks = if ((x + 2 * c as i32).div_euclid(7) + y.div_euclid(5)) % 2 == 0 { 0.2 } else { 0.0 };
            let waves = 0.1 * ((x as f32 * 0.37 + c as f32).sin() + (y as f32 * 0.23).cos() + ((x + y) as f32 * 0.11).sin());
            let noise = if (x * 7 + y * 13 + c as i32).rem_euclid(3) == 0 { 0.003 } else { -0.002 };
            *v = 0.4 + checks + waves + noise;
        }
        if alpha && let Some(a) = px.last_mut() {
            *a = if (x + 3 * y).rem_euclid(11) == 0 { 0.0 } else { 0.25 + 0.75 * ((x * y).rem_euclid(5) as f32 / 4.0) };
        }
    }
    img
}

const BLURS: [SharpenBlur; 3] = [SharpenBlur::Gaussian, SharpenBlur::Lens, SharpenBlur::Motion];

/// With Use Legacy on, Reduce Noise has no effect on the pixels, for every blur; without it, it has.
#[test]
fn reduce_noise_has_no_effect_with_use_legacy() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    for blur in BLURS {
        for more_accurate in [false, true] {
            let of = |noise: f32| kernel(&smart(blur, 150.0, 2.0, noise, legacy(more_accurate)), &img, rect, &ctx);
            assert!(of(0.0) == of(10.0) && of(0.0) == of(100.0), "{blur:?}, More Accurate {more_accurate}");
        }
        // The newer variant's Reduce Noise still counts. Gaussian Blur without a fade is the plain filter.
        let newer = |noise: f32| match blur {
            SharpenBlur::Gaussian => kernel(&FilterParams::SmartSharpen { amount: 150.0, radius: 2.0, reduce_noise: noise }, &img, rect, &ctx),
            _ => kernel(&smart(blur, 150.0, 2.0, noise, SharpenOptions::default()), &img, rect, &ctx),
        };
        assert!(newer(0.0) != newer(100.0), "{blur:?}");
    }
}

/// Use Legacy is another filter than the newer one for Lens Blur, and More Accurate another one again. More Accurate
/// without Use Legacy is nothing: the menu greys it.
#[test]
fn the_variants_differ_for_lens_blur() {
    let fmt = PixelFormat::RGBA8;
    let row = |options: SharpenOptions| across(&sharpened(fmt, 64.0, 192.0, &measured(SharpenBlur::Lens, options)), 6, 13);
    let (newer, older, accurate) = (row(SharpenOptions::default()), row(legacy(false)), row(legacy(true)));
    assert_ne!(newer, older);
    assert_ne!(older, accurate);
    assert_eq!(row(SharpenOptions { more_accurate: true, ..SharpenOptions::default() }), newer);
}

/// Not measured in #32024 and kept as they were: Motion Blur under Use Legacy is #32018's Motion Blur (without Reduce
/// Noise), and More Accurate changes neither Motion Blur nor Gaussian Blur.
#[test]
fn what_was_not_measured_keeps_its_pixels() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    let motion = |options: SharpenOptions| {
        kernel(
            &FilterParams::SmartSharpenRemove { amount: 120.0, radius: 4.0, reduce_noise: 0.0, blur: SharpenBlur::Motion, angle: 30.0, options },
            &img,
            rect,
            &ctx,
        )
    };
    assert!(motion(legacy(false)) == motion(SharpenOptions::default()));
    assert!(motion(legacy(true)) == motion(SharpenOptions::default()));
    let gaussian = |options: SharpenOptions| kernel(&smart(SharpenBlur::Gaussian, 120.0, 4.0, 0.0, options), &img, rect, &ctx);
    assert!(gaussian(legacy(true)) == gaussian(legacy(false)));
}

/// The Shadows / Highlights section stays available with Use Legacy: its fades hold the older variant back too.
#[test]
fn the_fades_work_with_use_legacy() {
    let fmt = PixelFormat::new(ColorMode::Rgb, photocraft_color::SampleType::F32, false);
    for blur in BLURS {
        for more_accurate in [false, true] {
            let faded = SharpenOptions { shadows: SharpenFade { amount: 100.0, width: 100.0, radius: 1.0 }, ..legacy(more_accurate) };
            let row = across(&sharpened(fmt, 0.0, 128.0, &measured(blur, faded)), 6, 12);
            assert!(row[..6].iter().all(|v| *v == 0.0), "{blur:?}: {row:?}");
            let plain = across(&sharpened(fmt, 0.0, 128.0, &measured(blur, legacy(more_accurate))), 6, 12);
            assert!(plain[..6].iter().any(|v| *v < -1.0), "{blur:?}: {plain:?}");
            assert!(row[6] > 128.0 && row[6] < plain[6], "{blur:?}: {row:?} and {plain:?}");
        }
    }
}

/// A pixel gets the same value whichever tile computes it; a flat picture and coverage stay; the halo covers what a
/// tile reads.
#[test]
fn tiles_flat_areas_and_coverage() {
    let rect = Rect::new(-9, -5, 70, 44);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    let wide = scene(Rect::new(0, 0, 120, 90), 4, true);
    let wide_ctx = Ctx { bounds: wide.rect, mode: ColorMode::Rgb, alpha: true };
    let mut flat = Image::new(rect, 4);
    for px in flat.data.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[0.3, 0.6, 0.9, 1.0]);
    }
    for blur in BLURS {
        for more_accurate in [false, true] {
            for (amount, radius) in [(100.0, 3.0), (200.0, 1.0), (60.0, 9.5), (150.0, 0.1)] {
                let p = smart(blur, amount, radius, 10.0, legacy(more_accurate));
                for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
                    let mut s = photocraft_raster::Surface::new(fmt);
                    s.write_region(rect, &img.data);
                    let whole = apply_tiled(&s, &p, rect, rect, None, 256, Some(rect)).read_region(rect);
                    for tile in [7, 32] {
                        assert!(whole == apply_tiled(&s, &p, rect, rect, None, tile, Some(rect)).read_region(rect), "{p:?} in {fmt:?}, tiles of {tile}");
                    }
                }
                let flat_out = kernel(&p, &flat, rect, &ctx);
                let off = flat_out.iter().zip(&flat.data).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                assert!(off <= 1e-6, "{p:?} changed a flat picture by {off}");
                let got = kernel(&p, &img, rect, &ctx);
                for (before, after) in img.data.as_chunks::<4>().0.iter().zip(got.as_chunks::<4>().0) {
                    assert_eq!(before[3], after[3], "{p:?} changed coverage");
                    if before[3] == 0.0 {
                        assert_eq!(before, after, "{p:?} changed a pixel without coverage");
                    }
                    assert!(after.iter().all(|v| v.is_finite()), "{p:?}");
                }
                let Halo::Radius(halo) = p.halo() else { panic!("{p:?} reads a fixed margin") };
                let out = Rect::new(50, 40, 62, 49);
                let window = out.inflate(halo);
                let mut cut = Image::new(window, 4);
                cut.data = wide.crop(window);
                assert!(kernel(&p, &wide, out, &wide_ctx) == kernel(&p, &cut, out, &wide_ctx), "{p:?} reads beyond its halo of {halo}");
            }
        }
    }
}

/// Settings and pictures that make no sense give a picture, not a crash.
#[test]
fn hostile_settings_do_not_crash() {
    let rect = Rect::new(0, 0, 24, 18);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let mut img = scene(rect, 4, true);
    img.data[4 * 30] = f32::NAN;
    img.data[4 * 31 + 1] = f32::INFINITY;
    img.data[4 * 32 + 2] = -1e30;
    let wild = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30, f32::MIN_POSITIVE];
    for blur in BLURS {
        for more_accurate in [false, true] {
            for &amount in &wild {
                for &radius in &wild {
                    let p = smart(blur, amount, radius, f32::NAN, legacy(more_accurate));
                    let _ = p.halo();
                    assert_eq!(kernel(&p, &img, rect, &ctx).len(), img.data.len(), "{p:?}");
                }
            }
            let p = smart(blur, 500.0, 64.0, 100.0, legacy(more_accurate));
            assert!(matches!(p.halo(), Halo::Radius(r) if (1..=300).contains(&r)), "{:?}", p.halo());
            assert!(kernel(&p, &img, Rect::new(5, 5, 5, 9), &ctx).is_empty());
            let only_alpha = Image::new(rect, 1);
            assert_eq!(kernel(&p, &only_alpha, rect, &ctx), only_alpha.data);
        }
    }
    assert!(!edge(PixelFormat::RGBA8, 1.0, 2.0).read_region(CANVAS).is_empty());
}

/// A filter stored before the menu existed is the newer variant, and the older one reads back as written.
#[test]
fn stored_settings_read_back() {
    let old = r#"{"filter":"smartSharpenRemove","amount":100.0,"radius":3.0,"reduceNoise":0.0,"blur":"lens","angle":0.0}"#;
    assert_eq!(serde_json::from_str::<FilterParams>(old).unwrap(), measured(SharpenBlur::Lens, SharpenOptions::default()));
    for blur in BLURS {
        for more_accurate in [false, true] {
            let p = measured(blur, legacy(more_accurate));
            let text = serde_json::to_string(&p).unwrap();
            assert!(text.contains(r#""legacy":true"#), "{text}");
            assert_eq!(serde_json::from_str::<FilterParams>(&text).unwrap(), p, "{text}");
        }
    }
}
