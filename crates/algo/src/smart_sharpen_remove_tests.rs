//! Smart Sharpen's Remove set to Lens Blur and Motion Blur (#32018): the measured edges, and what holds for every
//! setting.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::image::Image;
use crate::sharpen::remove::probe;
use crate::{Ctx, FilterParams, Halo, SharpenBlur, apply_in, apply_tiled, kernel};

const CANVAS: Rect = Rect::new(0, 0, 48, 12);
/// The column right of the edge.
const EDGE: i32 = 24;

fn remove(blur: SharpenBlur, amount: f32, radius: f32, reduce_noise: f32, angle: f32) -> FilterParams {
    FilterParams::SmartSharpenRemove { amount, radius, reduce_noise, blur, angle, options: Default::default() }
}

/// A canvas with `low` left of a vertical edge and `high` right of it, in levels of 255, in every colour channel.
fn edge(fmt: PixelFormat, low: f32, high: f32) -> Surface {
    let mut s = Surface::new(fmt);
    let n = fmt.channels();
    let data: Vec<f32> = (CANVAS.y0..CANVAS.y1)
        .flat_map(|_| CANVAS.x0..CANVAS.x1)
        .flat_map(|x| {
            (0..n).map(move |c| {
                if fmt.alpha && c + 1 == n {
                    1.0
                } else if x < EDGE {
                    low / 255.0
                } else {
                    high / 255.0
                }
            })
        })
        .collect();
    s.write_region(CANVAS, &data);
    s
}

/// The first channel of the middle row around the edge, `before` pixels left of it and on to `len`, in levels of 255.
fn across(s: &Surface, before: i32, len: usize) -> Vec<f32> {
    let n = s.format().channels();
    let row = s.read_region(Rect::new(EDGE - before, 6, EDGE - before + len as i32, 7));
    row.chunks_exact(n).map(|px| px[0] * 255.0).collect()
}

fn sharpened(fmt: PixelFormat, low: f32, high: f32, p: &FilterParams) -> Surface {
    apply_in(&edge(fmt, low, high), p, CANVAS, CANVAS, None, CANVAS)
}

const DEPTHS: [SampleType; 3] = [SampleType::U8, SampleType::U16, SampleType::F32];

/// A measured row is met within 2 levels at 8 bits, where the reference was measured, and at 16 and 32 bits.
fn assert_row(p: &FilterParams, low: f32, high: f32, want: &[f32]) {
    for depth in DEPTHS {
        for alpha in [false, true] {
            let got = across(&sharpened(PixelFormat::new(ColorMode::Rgb, depth, alpha), low, high, p), 6, want.len());
            // 8 bits store whole levels; the deeper results are compared as the levels they round to.
            let worst =
                got.iter().zip(want).map(|(g, w)| (g.round() - w).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) });
            assert!(worst <= 2.0, "{p:?} at {depth:?}, alpha {alpha}: {got:?} is {worst} levels from {want:?}");
        }
    }
}

#[test]
fn lens_blur_meets_the_measured_edges() {
    let p = remove(SharpenBlur::Lens, 100.0, 3.0, 0.0, 0.0);
    assert_row(&p, 64.0, 192.0, &[64.0, 64.0, 64.0, 63.0, 49.0, 26.0, 238.0, 210.0, 194.0, 191.0, 192.0, 192.0, 192.0]);
    assert_row(&p, 20.0, 60.0, &[20.0, 20.0, 20.0, 20.0, 15.0, 8.0, 74.0, 66.0, 61.0, 60.0]);
}

#[test]
fn lens_blur_meets_the_measured_edge_at_the_default_settings() {
    let p = remove(SharpenBlur::Lens, 200.0, 1.0, 10.0, 0.0);
    assert_row(&p, 64.0, 192.0, &[64.0, 64.0, 64.0, 64.0, 67.0, 30.0, 251.0, 186.0, 192.0]);
}

#[test]
fn motion_blur_along_the_row_meets_the_measured_edges() {
    let p = remove(SharpenBlur::Motion, 100.0, 3.0, 0.0, 0.0);
    assert_row(&p, 64.0, 192.0, &[64.0, 64.0, 64.0, 66.0, 55.0, 22.0, 222.0, 191.0, 192.0]);
    assert_row(&p, 20.0, 60.0, &[20.0, 20.0, 20.0, 21.0, 17.0, 7.0, 69.0, 60.0, 60.0]);
}

/// Motion along the edge has nothing to take away: both measured edges stay as they are.
#[test]
fn motion_blur_along_the_edge_changes_nothing() {
    for angle in [90.0, -90.0, 270.0] {
        let p = remove(SharpenBlur::Motion, 100.0, 3.0, 0.0, angle);
        for (low, high) in [(64.0, 192.0), (20.0, 60.0)] {
            for depth in DEPTHS {
                let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
                let before = edge(fmt, low, high);
                let after = apply_in(&before, &p, CANVAS, CANVAS, None, CANVAS);
                let (before, after) = (before.read_region(CANVAS), after.read_region(CANVAS));
                let worst =
                    before.iter().zip(&after).map(|(b, a)| (b - a).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) });
                assert!(worst <= 1e-6, "{angle} degrees at {depth:?}: changed by {worst}");
            }
        }
    }
}

/// The two modes are not each other, and neither is the Gaussian filter.
#[test]
fn the_three_blurs_give_three_results() {
    let fmt = PixelFormat::RGBA8;
    let gaussian = across(&sharpened(fmt, 64.0, 192.0, &FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 }), 6, 13);
    let lens = across(&sharpened(fmt, 64.0, 192.0, &remove(SharpenBlur::Lens, 100.0, 3.0, 0.0, 0.0)), 6, 13);
    let motion = across(&sharpened(fmt, 64.0, 192.0, &remove(SharpenBlur::Motion, 100.0, 3.0, 0.0, 0.0)), 6, 13);
    assert_ne!(gaussian, lens);
    assert_ne!(gaussian, motion);
    assert_ne!(lens, motion);
}

/// A picture with detail in every direction, values between 0.2 and 0.8.
fn scene(rect: Rect, n: usize, alpha: bool) -> Image {
    let mut img = Image::new(rect, n);
    for (i, px) in img.data.chunks_exact_mut(n).enumerate() {
        let (x, y) = (rect.x0 + (i % rect.width() as usize) as i32, rect.y0 + (i / rect.width() as usize) as i32);
        for (c, v) in px.iter_mut().enumerate() {
            let checks = if ((x + 2 * c as i32).div_euclid(7) + y.div_euclid(5)) % 2 == 0 { 0.2 } else { 0.0 };
            let waves = 0.1 * ((x as f32 * 0.37 + c as f32).sin() + (y as f32 * 0.23).cos() + ((x + y) as f32 * 0.11).sin());
            *v = 0.4 + checks + waves;
        }
        if alpha && let Some(a) = px.last_mut() {
            *a = if (x + 3 * y).rem_euclid(11) == 0 { 0.0 } else { 0.25 + 0.75 * ((x * y).rem_euclid(5) as f32 / 4.0) };
        }
    }
    img
}

fn surface_of(img: &Image, fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    s.write_region(img.rect, &img.data);
    s
}

fn modes() -> Vec<FilterParams> {
    vec![
        remove(SharpenBlur::Lens, 100.0, 3.0, 0.0, 0.0),
        remove(SharpenBlur::Lens, 200.0, 1.0, 10.0, 0.0),
        remove(SharpenBlur::Lens, 150.0, 0.1, 30.0, 0.0),
        remove(SharpenBlur::Lens, 60.0, 9.5, 0.0, 0.0),
        remove(SharpenBlur::Motion, 100.0, 3.0, 0.0, 0.0),
        remove(SharpenBlur::Motion, 120.0, 6.0, 5.0, 30.0),
        remove(SharpenBlur::Motion, 120.0, 4.5, 0.0, -75.0),
        remove(SharpenBlur::Motion, 80.0, 2.0, 0.0, 45.0),
    ]
}

/// A pixel gets the same value whichever tile computes it, at every depth, with and without a canvas edge to repeat.
#[test]
fn tiles_of_any_size_give_the_same_pixels() {
    let rect = Rect::new(-9, -5, 70, 44);
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAY8] {
        let s = surface_of(&scene(rect, fmt.channels(), fmt.alpha), fmt);
        for p in modes() {
            for extent in [None, Some(rect)] {
                let whole = apply_tiled(&s, &p, rect, rect, None, 256, extent).read_region(rect);
                for tile in [7, 32] {
                    let tiled = apply_tiled(&s, &p, rect, rect, None, tile, extent).read_region(rect);
                    assert!(whole == tiled, "{p:?} in {fmt:?} with tiles of {tile}, extent {extent:?}");
                }
            }
        }
    }
}

/// The halo a tile asks for holds everything the two blurs read: a tile cut out of a larger source is the same as
/// that tile computed from exactly its halo.
#[test]
fn the_halo_covers_what_a_tile_reads() {
    let ctx = Ctx { bounds: Rect::new(0, 0, 120, 90), mode: ColorMode::Rgb, alpha: true };
    let whole = scene(Rect::new(0, 0, 120, 90), 4, true);
    let out = Rect::new(50, 40, 62, 49);
    for p in modes() {
        let Halo::Radius(halo) = p.halo() else { panic!("{p:?} reads a fixed margin") };
        let from_all = kernel(&p, &whole, out, &ctx);
        let window = out.inflate(halo);
        let mut cut = Image::new(window, 4);
        cut.data = whole.crop(window);
        assert!(from_all == kernel(&p, &cut, out, &ctx), "{p:?} reads beyond its halo of {halo}");
    }
    for blur in [SharpenBlur::Lens, SharpenBlur::Motion] {
        for radius in [0.1, 0.3, 0.5, 0.9, 1.0, 1.7, 2.0, 3.0, 4.4, 8.0, 17.3, 33.0, 64.0] {
            for angle in [0.0, 1.0, 17.0, 30.0, 44.9, 45.0, 45.1, 60.0, 89.0, 90.0, 135.0, -20.0, 359.0] {
                let (weights, reach) = probe::weights(blur, radius, angle);
                assert!(reach <= probe::reach(blur, radius), "{blur:?} {radius} {angle}: reach {reach}");
                let total: f64 = weights.iter().map(|w| w.2).sum();
                assert!((total - 1.0).abs() < 1e-9, "{blur:?} {radius} {angle}: weights sum to {total}");
                assert!(weights.iter().all(|w| w.2 > 0.0 && w.2.is_finite()), "{blur:?} {radius} {angle}");
            }
        }
    }
}

/// A flat picture has nothing to sharpen, and coverage is never changed.
#[test]
fn flat_areas_and_coverage_stay() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    for p in modes() {
        let mut flat = Image::new(rect, 4);
        for px in flat.data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[0.3, 0.6, 0.9, 1.0]);
        }
        assert!(kernel(&p, &flat, rect, &ctx) == flat.data, "{p:?} changed a flat picture");

        let img = scene(rect, 4, true);
        let got = kernel(&p, &img, rect, &ctx);
        // At the smallest radius the point spread is one pixel, which leaves nothing to take away.
        let one_pixel = matches!(p, FilterParams::SmartSharpenRemove { radius, .. } if radius < 0.5);
        assert_eq!(got == img.data, one_pixel, "{p:?}");
        for (before, after) in img.data.as_chunks::<4>().0.iter().zip(got.as_chunks::<4>().0) {
            assert_eq!(before[3], after[3], "{p:?} changed coverage");
            if before[3] == 0.0 {
                assert_eq!(before, after, "{p:?} changed a pixel without coverage");
            }
            assert!(after.iter().all(|v| v.is_finite()), "{p:?}");
        }
    }
}

/// 32-bit samples far above white: a flat area keeps its brightness, and what lies beyond the filter's working range
/// stays as it is instead of being pulled towards that range.
#[test]
fn bright_hdr_samples_keep_their_level() {
    let rect = Rect::new(0, 0, 24, 18);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    for level in [4.0, 1000.0, 65_000.0, 1e6, -1e6, 3e30] {
        let mut flat = Image::new(rect, 3);
        flat.data.fill(level);
        for p in modes() {
            assert!(kernel(&p, &flat, rect, &ctx) == flat.data, "{p:?} changed a flat picture of level {level}");
        }
    }
    // One sample beyond the range in an ordinary picture: it stays, and the picture stays finite.
    let mut img = scene(rect, 3, false);
    let at = (9 * 24 + 12) * 3;
    img.data[at] = 1e6;
    for blur in [SharpenBlur::Lens, SharpenBlur::Motion] {
        let got = kernel(&remove(blur, 200.0, 3.0, 0.0, 30.0), &img, rect, &ctx);
        assert_eq!(got[at], 1e6, "{blur:?}");
        assert!(got.iter().all(|v| v.is_finite()), "{blur:?}");
    }
}

/// The colour under clear pixels does not reach their neighbours: with the clear pixels painted another colour, the
/// covered ones come out the same.
#[test]
fn clear_pixels_do_not_colour_their_neighbours() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    let mut painted = scene(rect, 4, true);
    for px in painted.data.as_chunks_mut::<4>().0.iter_mut().filter(|px| px[3] == 0.0) {
        px[..3].copy_from_slice(&[1.0, 0.0, 1.0]);
    }
    for p in modes() {
        let (a, b) = (kernel(&p, &img, rect, &ctx), kernel(&p, &painted, rect, &ctx));
        for (a, b) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, _)| a[3] > 0.0) {
            assert_eq!(a, b, "{p:?}");
        }
    }
}

/// The two ends of a line mean the same angle (#31151), and a full turn changes nothing.
#[test]
fn opposite_angles_are_the_same_line() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    let img = scene(rect, 3, false);
    for angle in [0.0, 30.0, 45.0, 90.0, -60.0] {
        let one = kernel(&remove(SharpenBlur::Motion, 100.0, 4.0, 0.0, angle), &img, rect, &ctx);
        for same in [angle + 180.0, angle - 180.0, angle + 360.0, angle - 360.0] {
            let other = kernel(&remove(SharpenBlur::Motion, 100.0, 4.0, 0.0, same), &img, rect, &ctx);
            let worst =
                one.iter().zip(&other).map(|(a, b)| (a - b).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) });
            assert!(worst < 1e-5, "{angle} and {same} differ by {worst}");
        }
    }
    // Lens Blur has no direction.
    let lens = |angle| kernel(&remove(SharpenBlur::Lens, 100.0, 4.0, 0.0, angle), &img, rect, &ctx);
    assert!(lens(0.0) == lens(77.0));
    // The angle turns the line: 30 degrees rises to the right, so it sharpens across a falling diagonal more than
    // -30 degrees does... the two differ.
    let turned = |angle| kernel(&remove(SharpenBlur::Motion, 100.0, 4.0, 0.0, angle), &img, rect, &ctx);
    assert!(turned(30.0) != turned(-30.0));
}

/// The line of 30 degrees rises to the right: the pixel reads up and to the right, and down and to the left.
#[test]
fn the_motion_line_rises_to_the_right_for_positive_angles() {
    let (weights, _) = probe::weights(SharpenBlur::Motion, 20.0, 30.0);
    let lean: f64 = weights.iter().map(|&(dx, dy, w)| w * f64::from(dx) * f64::from(dy)).sum();
    assert!(lean < -1.0, "y points down, so a rising line has dx and dy of opposite signs: {lean}");
    let (flat, reach) = probe::weights(SharpenBlur::Motion, 20.0, 0.0);
    assert!(flat.iter().all(|w| w.1 == 0), "0 degrees is a row");
    assert!(reach >= 10);
    let (upright, _) = probe::weights(SharpenBlur::Motion, 20.0, 90.0);
    assert!(upright.iter().all(|w| w.0 == 0), "90 degrees is a column");
}

/// The picture blurred by the same kind of blur comes back closer to the original, and closer than the Gaussian
/// filter brings it.
#[test]
fn a_blurred_picture_comes_back_closer_to_the_original() {
    let rect = Rect::new(0, 0, 96, 72);
    let inner = rect.inflate(-16);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    let original = scene(rect, 3, false);
    let distance = |data: &[f32], of: &Image| -> f64 {
        let crop = of.crop(inner);
        (data.iter().zip(&crop).map(|(a, b)| f64::from(a - b).powi(2)).sum::<f64>() / crop.len() as f64).sqrt()
    };
    for (blur, angle) in [(SharpenBlur::Lens, 0.0), (SharpenBlur::Motion, 0.0), (SharpenBlur::Motion, 30.0)] {
        let radius = 3.0;
        // Blur with the point spread the filter takes away.
        let (weights, _) = probe::weights(blur, radius, angle);
        let mut blurred = Image::new(rect, 3);
        for (i, v) in blurred.data.iter_mut().enumerate() {
            let (c, at) = (i % 3, i / 3);
            let (x, y) = ((at % rect.width() as usize) as i32, (at / rect.width() as usize) as i32);
            let read = |dx: i32, dy: i32| original.data[(((y + dy).clamp(0, 71) * 96 + (x + dx).clamp(0, 95)) * 3) as usize + c];
            *v = weights.iter().map(|&(dx, dy, w)| w * f64::from(read(dx, dy))).sum::<f64>() as f32;
        }
        let before = distance(&blurred.crop(inner), &original);
        let after = distance(&kernel(&remove(blur, 100.0, radius, 0.0, angle), &blurred, inner, &ctx), &original);
        let gaussian = distance(&kernel(&FilterParams::SmartSharpen { amount: 100.0, radius, reduce_noise: 0.0 }, &blurred, inner, &ctx), &original);
        println!("{blur:?} at {angle}: {before:.5} before, {after:.5} after, {gaussian:.5} with Gaussian Blur");
        assert!(after < 0.95 * before, "{blur:?} at {angle}: {before} before, {after} after");
        assert!(after < gaussian, "{blur:?} at {angle}: {after} after, {gaussian} with Gaussian Blur");
    }
}

/// Reduce Noise holds back small corrections and leaves a strong edge's nearly whole.
#[test]
fn reduce_noise_holds_back_small_corrections() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    let mut faint = Image::new(rect, 3);
    for (i, v) in faint.data.iter_mut().enumerate() {
        *v = 0.5 + if (i / 3) % 2 == 0 { 0.004 } else { -0.004 };
    }
    let change = |noise: f32| -> f32 {
        let got = kernel(&remove(SharpenBlur::Lens, 100.0, 2.0, noise, 0.0), &faint, rect, &ctx);
        got.iter().zip(&faint.data).map(|(a, b)| (a - b).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) })
    };
    assert!(change(0.0) > 0.0);
    assert!(change(100.0) < 0.5 * change(0.0), "{} at 100 %, {} at 0 %", change(100.0), change(0.0));
    // The two pixels at a strong edge keep theirs to within a level.
    let strong = |noise: f32| across(&sharpened(PixelFormat::RGBA8, 64.0, 192.0, &remove(SharpenBlur::Lens, 100.0, 3.0, noise, 0.0)), 1, 2);
    let (kept, all) = (strong(100.0), strong(0.0));
    assert!(kept.iter().zip(&all).all(|(k, a)| (k - a).abs() <= 1.0), "{kept:?} at 100 %, {all:?} at 0 %");
}

/// Settings and pictures that make no sense give a picture, not a crash: the source as it is, or finite samples.
#[test]
fn hostile_settings_and_pictures_do_not_crash() {
    let rect = Rect::new(0, 0, 24, 18);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    let wild = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30, -1e30, f32::MIN_POSITIVE];
    for blur in [SharpenBlur::Lens, SharpenBlur::Motion] {
        for &amount in &wild {
            for &radius in &wild {
                for &angle in &[f32::NAN, f32::INFINITY, 1e30, -1e30, 0.0] {
                    for &noise in &[f32::NAN, -5.0, 1e9] {
                        let p = remove(blur, amount, radius, noise, angle);
                        let _ = p.halo();
                        let got = kernel(&p, &img, rect, &ctx);
                        assert_eq!(got.len(), img.data.len(), "{p:?}");
                        assert!(got.iter().all(|v| v.is_finite()), "{p:?}");
                    }
                }
            }
        }
        // The largest settings of the dialog.
        let p = remove(blur, 500.0, 64.0, 100.0, 360.0);
        assert!(matches!(p.halo(), Halo::Radius(r) if (1..=300).contains(&r)), "{:?}", p.halo());
        assert!(kernel(&p, &img, Rect::new(4, 4, 9, 8), &ctx).iter().all(|v| v.is_finite()));
        // A source smaller than the tile's halo, an output outside the source, empty rectangles, no colour channel.
        let p = remove(blur, 100.0, 3.0, 0.0, 30.0);
        assert_eq!(kernel(&p, &img, Rect::new(100, 100, 104, 103), &ctx).len(), 4 * 3 * 4);
        assert!(kernel(&p, &img, Rect::new(5, 5, 5, 9), &ctx).is_empty());
        assert!(kernel(&p, &Image::new(Rect::new(0, 0, 0, 0), 4), Rect::new(0, 0, 0, 0), &ctx).is_empty());
        let only_alpha = Image::new(rect, 1);
        assert_eq!(kernel(&p, &only_alpha, rect, &ctx), only_alpha.data);
        // Samples that are no numbers, and far out of range (32-bit).
        let mut odd = scene(rect, 4, true);
        odd.data[4 * 30] = f32::NAN;
        odd.data[4 * 31 + 1] = f32::INFINITY;
        odd.data[4 * 32 + 2] = -1e30;
        odd.data[4 * 33 + 3] = f32::NAN;
        assert_eq!(kernel(&p, &odd, rect, &ctx).len(), odd.data.len());
    }
}

/// Old records without a blur are the Gaussian filter and stay it; the new ones read back as written.
#[test]
fn stored_settings_read_back() {
    let old: FilterParams = serde_json::from_str(r#"{"filter":"smartSharpen","amount":100.0,"radius":1.0,"reduceNoise":10.0}"#).unwrap();
    assert_eq!(old, FilterParams::SmartSharpen { amount: 100.0, radius: 1.0, reduce_noise: 10.0 });
    for p in modes() {
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<FilterParams>(&text).unwrap(), p, "{text}");
        assert_eq!(p.label(), "Smart Sharpen");
    }
}

/// Time for the dialog's default (Lens Blur, 200 %, 1 px) and a wider radius on one picture. Run in release:
/// `cargo test -p photocraft-algo --release --lib smart_sharpen_remove_tests::timing -- --ignored --nocapture`
/// (`SMART_SHARPEN_REMOVE_SIDE=6000` for a 24 MP picture).
#[test]
#[ignore = "timing, for release builds"]
fn timing() {
    let side: i32 = std::env::var("SMART_SHARPEN_REMOVE_SIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(2000);
    let rect = Rect::new(0, 0, side, side * 2 / 3);
    let s = surface_of(&scene(rect, 4, false), PixelFormat::RGBA8);
    let megapixels = f64::from(rect.width()) * f64::from(rect.height()) / 1e6;
    let mut settings = vec![("Gaussian Blur 1 px".to_owned(), FilterParams::SmartSharpen { amount: 200.0, radius: 1.0, reduce_noise: 10.0 })];
    for radius in [1.0, 3.0, 10.0, 64.0] {
        settings.push((format!("Lens Blur {radius} px"), remove(SharpenBlur::Lens, 200.0, radius, 10.0, 0.0)));
        settings.push((format!("Motion Blur {radius} px, 30 degrees"), remove(SharpenBlur::Motion, 200.0, radius, 10.0, 30.0)));
    }
    for (name, p) in settings {
        let start = std::time::Instant::now();
        let out = apply_in(&s, &p, rect, rect, None, rect);
        let took = start.elapsed();
        assert!(!out.read_region(Rect::new(0, 0, 4, 4)).is_empty());
        println!("{megapixels:.1} MP, {name}: {:.2} s", took.as_secs_f64());
    }
}
