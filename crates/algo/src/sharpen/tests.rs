use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::{Interrupt, Surface};
use std::time::Instant;

#[path = "reference.rs"]
pub(super) mod reference;

pub(super) fn source(rect: Rect, fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    for y in rect.y0..rect.y1 {
        let data: Vec<f32> = (rect.x0..rect.x1)
            .flat_map(|x| {
                (0..fmt.channels()).map(move |c| {
                    if fmt.alpha && c + 1 == fmt.channels() {
                        if (x + y).rem_euclid(17) == 0 { 0.0 } else { ((x ^ y).rem_euclid(255) + 1) as f32 / 255.0 }
                    } else {
                        let value = ((x * (7 + c as i32) + y * 13).rem_euclid(257)) as f32 / 256.0;
                        if fmt.sample == SampleType::F32 { 3.0 * value - 0.5 } else { value }
                    }
                })
            })
            .collect();
        s.write_region(Rect::new(rect.x0, y, rect.x1, y + 1), &data);
    }
    s
}

// Preserve the surrounding tiled workload as well as the old convolution: halo reads,
// automatic tiles, grouping, selection mixing, writes and pruning are timed in both paths.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_reference(
    s: &Surface,
    p: &crate::FilterParams,
    area: Rect,
    bounds: Rect,
    sel: Option<&Surface>,
    extent: Option<Rect>,
    tile: i32,
) -> Surface {
    let crate::FilterParams::UnsharpMask { amount, radius, threshold } = *p else { panic!("unsharp params") };
    let crate::Halo::Radius(halo) = p.halo_for(bounds) else { panic!("radius halo") };
    let fmt = s.format();
    let ctx = Ctx { bounds, mode: fmt.mode, alpha: fmt.alpha };
    let tiles: Vec<_> = (area.y0..area.y1)
        .step_by(tile as usize)
        .flat_map(|y| (area.x0..area.x1).step_by(tile as usize).map(move |x| Rect::new(x, y, (x + tile).min(area.x1), (y + tile).min(area.y1))))
        .collect();
    let group = (crate::RESULT_BUDGET / ((tile as usize).pow(2) * fmt.channels() * 4)).max(workers()).max(1);
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let ctl = Interrupt::NONE;
    let run = |t: &Rect| {
        let src = match extent {
            Some(e) => Image::read_clamped(s, t.inflate(halo), e),
            None => Image::read(s, t.inflate(halo)),
        };
        let mut data = reference::unsharp(&src, *t, &ctx, amount, radius, threshold);
        if let Some(sel) = sel {
            crate::mix_selection(&mut data, *t, sel, &src, fmt.alpha);
        }
        let done = finished.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        ctl.progress(0.98 * done as f32 / tiles.len().max(1) as f32);
        (*t, data)
    };
    let mut out = s.clone();
    for chunk in tiles.chunks(group) {
        #[cfg(not(target_arch = "wasm32"))]
        let results: Vec<_> = {
            use rayon::prelude::*;
            chunk.par_iter().map(run).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let results: Vec<_> = chunk.iter().map(run).collect();
        for (t, data) in results {
            out.write_region(t, &data);
        }
    }
    out.prune();
    out
}

fn workers() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rayon::current_num_threads()
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

#[test]
fn frozen_reference_matches_current_kernel() {
    let out = Rect::new(-3, 2, 16, 15);
    let src = Image { rect: out.inflate(13), ch: 4, data: (0..(out.width() + 26) * (out.height() + 26) * 4).map(|i| (i % 127) as f32 / 126.0).collect() };
    let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha: true };
    for radius in [0.1, 0.6, 1.5, 4.0] {
        assert_eq!(unsharp(&src, out, &ctx, 150.0, radius, 8.0), reference::unsharp(&src, out, &ctx, 150.0, radius, 8.0));
    }
}

fn same_bits(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
        assert!(a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan(), "sample {i}: {a:?} ({:x}) != {b:?} ({:x})", a.to_bits(), b.to_bits());
    }
}

#[test]
fn exact_kernel_across_models_depths_edges_and_thresholds() {
    let modes = [
        ColorMode::Bitmap,
        ColorMode::Grayscale,
        ColorMode::Duotone,
        ColorMode::Indexed,
        ColorMode::Rgb,
        ColorMode::Cmyk,
        ColorMode::Lab,
        ColorMode::Multichannel,
    ];
    for mode in modes {
        for depth in SampleType::ALL {
            for alpha in [false, true] {
                let fmt = PixelFormat::new(mode, depth, alpha);
                let area = Rect::new(-3, 2, 8, 7);
                let mut surface = source(area, fmt);
                if depth == SampleType::F32 {
                    // HDR, negative, signed zero, subnormal and nonfinite samples; colour is
                    // never clamped by this filter. Transparent hidden colour must survive.
                    let px: Vec<f32> = (0..fmt.channels()).map(|c| if alpha && c + 1 == fmt.channels() { 0.0 } else { -4.0 }).collect();
                    surface.fill_rect(Rect::new(0, 3, 1, 4), &px);
                    for (x, value) in [3.5, -0.0, f32::MIN_POSITIVE, f32::INFINITY, f32::NAN].into_iter().enumerate() {
                        let mut px = vec![value; fmt.channels()];
                        if alpha {
                            *px.last_mut().unwrap() = if x == 2 { 1e-8 } else { 1.0 };
                        }
                        surface.fill_rect(Rect::new(x as i32, 5, x as i32 + 1, 6), &px);
                    }
                }
                let ctx = Ctx { bounds: area, mode, alpha };
                for radius in [0.0, 0.049, 0.1, 0.6, 1.5, 4.0, 17.25] {
                    let src = Image::read_clamped(&surface, area.inflate((radius * 3.0_f32).ceil() as i32 + 1), area);
                    for (amount, threshold) in [(0.0, 0.0), (50.0, 0.0), (500.0, 8.0), (300.0, 255.0)] {
                        same_bits(&unsharp(&src, area, &ctx, amount, radius, threshold), &reference::unsharp(&src, area, &ctx, amount, radius, threshold));
                    }
                    // An incomplete halo has zero extension, even with alpha.
                    let src = Image::read(&surface, area);
                    let out = Rect::new(-5, 1, 10, 8);
                    same_bits(&unsharp(&src, out, &ctx, 150.0, radius, 8.0), &reference::unsharp(&src, out, &ctx, 150.0, radius, 8.0));
                }
            }
        }
    }
}

#[test]
fn exact_threshold_boundary_and_degenerate_images() {
    for (w, h, n) in [(1, 1, 1), (1, 7, 2), (9, 1, 3), (7, 5, 4), (2, 3, 5), (5, 2, 7)] {
        let out = Rect::new(-2, 3, w - 2, h + 3);
        let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha: n % 2 == 0 };
        let src = Image { rect: out, ch: n, data: (0..w * h * n as i32).map(|i| if i % 7 == 0 { -0.0 } else { (i % 17) as f32 / 16.0 }).collect() };
        for radius in [0.0, 0.1, 0.75, 8.5, 64.0] {
            let k = reference::gaussian_kernel(radius);
            let blurred = reference::conv_sep(&src, out, &k, &k, ctx.alpha);
            for (&o, &b) in src.data.iter().zip(&blurred).take(8) {
                let boundary = ((o - b).abs() + 1e-6) * 255.0;
                for threshold in [boundary, f32::from_bits(boundary.to_bits().saturating_sub(1)), f32::from_bits(boundary.to_bits() + 1)] {
                    let expected = reference::unsharp_from_blur(&src, out, &ctx, 500.0, threshold, &blurred);
                    same_bits(&unsharp(&src, out, &ctx, 500.0, radius, threshold), &expected);
                }
            }
        }
    }
    let empty = Image { rect: Rect::EMPTY, ch: 4, data: Vec::new() };
    let ctx = Ctx { bounds: Rect::EMPTY, mode: ColorMode::Rgb, alpha: true };
    assert!(unsharp(&empty, Rect::EMPTY, &ctx, 100.0, 1.0, 0.0).is_empty());
}

#[test]
fn exact_tiled_selected_outputs_and_cancellation() {
    let bounds = Rect::new(-13, -7, 281, 271);
    let area = Rect::new(-3, 5, 273, 265);
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(area, &[0.4]);
    sel.fill_rect(Rect::new(250, 250, 270, 265), &[1.0]);
    for (di, depth) in SampleType::ALL.into_iter().enumerate() {
        let surface = source(bounds, PixelFormat::new(ColorMode::Rgb, depth, true));
        for (ri, radius) in [0.6, 3.0, 10.0].into_iter().enumerate() {
            let p = crate::FilterParams::UnsharpMask { amount: 150.0, radius, threshold: 8.0 };
            for extent in [None, Some(bounds)] {
                let expected = apply_reference(&surface, &p, area, bounds, Some(&sel), extent, 256);
                // Keep every depth/radius, depth/tile and radius/tile pair, with both extents.
                for (ti, tile) in [63, 256, 512].into_iter().enumerate() {
                    if ti != (di + ri) % 3 {
                        continue;
                    }
                    let actual = crate::apply_tiled(&surface, &p, area, bounds, Some(&sel), tile, extent);
                    assert_eq!(expected.to_interleaved(bounds), actual.to_interleaved(bounds));
                }
            }
            let cancelled = std::sync::atomic::AtomicBool::new(false);
            let cancel = || cancelled.load(std::sync::atomic::Ordering::Relaxed);
            let progress = |_| cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            let ctl = Interrupt::new(&cancel, &progress);
            let input = surface.to_interleaved(bounds);
            assert!(crate::apply_in_with(&surface, &p, area, bounds, Some(&sel), bounds, &ctl).is_none());
            assert_eq!(surface.to_interleaved(bounds), input);
        }
    }
}

#[test]
fn smart_sharpen_keeps_selected_pixels_identical_to_the_original_kernel() {
    let area = Rect::new(-9, -3, 501, 20);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(Rect::new(-9, -3, 475, 20), &[0.4]);
    selection.fill_rect(Rect::new(427, 1, 473, 12), &[1.0]);

    for format in [PixelFormat::GRAY8, PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let surface = source(area, format);
        let ctx = Ctx { bounds: area, mode: format.mode, alpha: format.alpha };
        for (radius, reduce_noise) in [(0.1, 0.0), (1.0, 10.0), (64.0, 100.0)] {
            let original = Image::read_clamped(&surface, area.inflate((radius * 3.0_f32).ceil() as i32), area);
            let kernel = reference::gaussian_kernel(radius);
            let blurred = reference::conv_sep(&original, area, &kernel, &kernel, format.alpha);
            let mut expected = original.crop(area);
            let channels = format.channels();
            for (pixel, blurred) in expected.chunks_exact_mut(channels).zip(blurred.chunks_exact(channels)) {
                if format.alpha && pixel[channels - 1] <= 0.0 {
                    continue;
                }
                for (original, blurred) in pixel.iter_mut().zip(blurred).take(format.mode.color_channels()) {
                    let delta = *original - blurred;
                    let keep = 1.0 - reduce_noise / 100.0 * (-(delta.abs() * 40.0)).exp();
                    *original += 5.0 * delta * keep;
                }
            }
            same_bits(&smart(&original, area, &ctx, 500.0, radius, reduce_noise), &expected);
            crate::mix_selection(&mut expected, area, &selection, &original, format.alpha);
            let mut expected_surface = surface.clone();
            expected_surface.write_region(area, &expected);
            let params = crate::FilterParams::SmartSharpen { amount: 500.0, radius, reduce_noise };
            let actual = crate::apply_in(&surface, &params, area, area, Some(&selection), area);
            assert_eq!(actual.to_interleaved(area), expected_surface.to_interleaved(area), "{format:?} at radius {radius}");
        }
    }
}

#[test]
fn fast_smart_sharpen_keeps_full_resolution_detail_and_matches_the_exact_preview_closely() {
    let area = Rect::new(-19, -8, 524, 35);
    let format = PixelFormat::RGBA8;
    let mut surface = Surface::new(format);
    for y in area.y0..area.y1 {
        let row: Vec<_> = (area.x0..area.x1)
            .flat_map(|x| {
                let step = if x < 185 { 0.44 } else { 0.55 };
                let detail = if (x + y).rem_euclid(2) == 0 { 0.01 } else { -0.01 };
                let alpha = if x < 45 {
                    0.0
                } else if x < 340 {
                    0.5
                } else {
                    1.0
                };
                [step + detail, step, step - detail, alpha]
            })
            .collect();
        surface.write_region(Rect::new(area.x0, y, area.x1, y + 1), &row);
    }
    // The partial selection edges and the change in coverage straddle output tiles.
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(Rect::new(41, area.y0, 508, area.y1), &[0.5]);
    selection.fill_rect(Rect::new(120, area.y0, 465, area.y1), &[1.0]);
    let original = surface.to_interleaved(area);
    for radius in [16.0, 40.0, 64.0] {
        let params = crate::FilterParams::SmartSharpen { amount: 500.0, radius, reduce_noise: 35.0 };
        let exact = crate::try_apply_in_with(&surface, &params, area, area, Some(&selection), area, &Interrupt::NONE).unwrap().to_interleaved(area);
        let fast = crate::try_apply_preview_in_with(&surface, &params, area, area, Some(&selection), area, &Interrupt::NONE).unwrap().to_interleaved(area);
        assert_ne!(fast, original);
        assert_eq!(fast.len(), exact.len());
        for ((fast, exact), original) in fast.as_chunks::<4>().0.iter().zip(exact.as_chunks::<4>().0).zip(original.as_chunks::<4>().0) {
            assert_eq!(fast[3], exact[3]);
            for channel in 0..3 {
                assert!(fast[channel].abs_diff(exact[channel]) <= 2, "radius {radius}: {fast:?} vs {exact:?}");
            }
            if exact[0].abs_diff(exact[1]) > original[0].abs_diff(original[1]) + 2 {
                assert!((fast[0] > fast[1]) == (original[0] > original[1]), "the one-pixel detail was lost");
            }
        }
    }
}

#[test]
fn smart_sharpen_cancels_a_stale_preview_before_finishing_its_tile() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    let area = Rect::new(0, 0, 64, 64);
    let surface = source(area, PixelFormat::RGBA8);
    let params = crate::FilterParams::SmartSharpen { amount: 500.0, radius: 64.0, reduce_noise: 100.0 };
    let checks = AtomicUsize::new(0);
    let reported_progress = AtomicBool::new(false);
    let cancel = || checks.fetch_add(1, Relaxed) >= 12;
    let progress = |_| reported_progress.store(true, Relaxed);
    let ctl = Interrupt::new(&cancel, &progress);

    let result = crate::try_apply_in_with(&surface, &params, area, area, None, area, &ctl);
    assert!(matches!(result, Err(crate::ApplyError::Cancelled)));
    assert!(!reported_progress.load(Relaxed), "the stale request finished its only tile");
}

#[test]
fn preserve_details_resampling_keeps_the_same_sharpening() {
    use crate::resample::{Resample, resize_surface};
    let src = Rect::new(-3, 2, 19, 17);
    let (sx, sy) = (2.0, 1.5);
    let dst = crate::resample::scaled_rect(src, sx, sy);
    for depth in SampleType::ALL {
        for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
            let s = source(src, PixelFormat::new(mode, depth, true));
            let resized = resize_surface(&s, sx, sy, Resample::Lanczos);
            let p = crate::FilterParams::UnsharpMask { amount: 30.0, radius: 0.6 * sx.max(sy) as f32, threshold: 0.0 };
            let area = crate::output_area(&p, resized.content_bounds(), dst, None);
            let expected = apply_reference(&resized, &p, area, dst, None, None, crate::auto_tile(&p, dst));
            let actual = resize_surface(&s, sx, sy, Resample::PreserveDetails);
            assert_eq!(actual.to_interleaved(area), expected.to_interleaved(area));
        }
    }
}

#[test]
fn flat_fields_and_sharp_edges_keep_exact_halos() {
    let out = Rect::new(0, 0, 17, 9);
    for alpha in [false, true] {
        let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha };
        for radius in [0.1, 0.6, 3.25, 64.0] {
            let rect = out.inflate((radius * 3.0_f32).ceil() as i32 + 1);
            for edge in [false, true] {
                let n = 3 + usize::from(alpha);
                let data = (rect.y0..rect.y1)
                    .flat_map(|_| {
                        (rect.x0..rect.x1).flat_map(|x| {
                            (0..n).map(move |c| {
                                if alpha && c + 1 == n {
                                    0.7
                                } else if edge && x >= 8 {
                                    0.75
                                } else {
                                    0.25
                                }
                            })
                        })
                    })
                    .collect();
                let src = Image { rect, ch: n, data };
                same_bits(&unsharp(&src, out, &ctx, 300.0, radius, 0.0), &reference::unsharp(&src, out, &ctx, 300.0, radius, 0.0));
            }
        }
    }
}

#[test]
fn malformed_inputs_and_allocations_stop_gracefully() {
    let rect = Rect::new(0, 0, 2, 2);
    let src = Image { rect, ch: 1, data: vec![0.5; 4] };
    let ctx = Ctx { bounds: rect, mode: ColorMode::Grayscale, alpha: false };
    for (amount, radius, threshold) in [(f32::NAN, 1.0, 0.0), (100.0, f32::INFINITY, 0.0), (100.0, -1.0, 0.0), (100.0, f32::MAX, 0.0), (100.0, 1.0, f32::NAN)] {
        assert!(exact::run(&src, rect, &ctx, amount, radius, threshold, &Interrupt::NONE).is_none());
        let s = source(rect, PixelFormat::GRAY8);
        let p = crate::FilterParams::UnsharpMask { amount, radius, threshold };
        assert!(crate::apply_in_with(&s, &p, rect, rect, None, rect, &Interrupt::NONE).is_none());
        assert_eq!(crate::apply_in(&s, &p, rect, rect, None, rect), s);
    }
    let with = |edit: &dyn Fn(&mut Image)| {
        let mut bad = src.clone();
        edit(&mut bad);
        bad
    };
    for bad in [with(&|i| i.ch = 0), with(&|i| i.data = vec![0.0]), with(&|i| i.rect = Rect::new(5, 0, 0, 2))] {
        assert!(exact::run(&bad, rect, &ctx, 100.0, 1.0, 0.0, &Interrupt::NONE).is_none());
    }
    for rect in [Rect::new(i32::MIN, 0, i32::MAX, 2), Rect::new(0, 0, 300_000, 300_000), Rect::new(2, 0, 0, 2)] {
        assert!(exact::run(&src, rect, &ctx, 100.0, 1.0, 0.0, &Interrupt::NONE).is_none());
    }
    let s = source(Rect::new(0, 0, 2, 2), PixelFormat::GRAY8);
    let p = crate::FilterParams::UnsharpMask { amount: 100.0, radius: 1.0, threshold: 0.0 };
    for tile in [i32::MIN, 0, i32::MAX] {
        let r = s.content_bounds();
        assert_eq!(crate::apply_tiled(&s, &p, r, r, None, tile, Some(r)), crate::apply_in(&s, &p, r, r, None, r));
    }
    // Allocation/geometry guard prevents a huge halo read before allocating it.
    let p = crate::FilterParams::UnsharpMask { amount: 100.0, radius: 15_446.0, threshold: 0.0 };
    assert!(crate::apply_in_with(&s, &p, s.content_bounds(), s.content_bounds(), None, s.content_bounds(), &Interrupt::NONE).is_none());
}

#[test]
fn maximum_supported_radius_matches_the_frozen_kernel() {
    let out = Rect::new(0, 0, 1, 1);
    let src = Image { rect: out, ch: 1, data: vec![0.75] };
    let ctx = Ctx { bounds: out, mode: ColorMode::Grayscale, alpha: false };
    same_bits(&unsharp(&src, out, &ctx, 500.0, 1000.0, 8.0), &reference::unsharp(&src, out, &ctx, 500.0, 1000.0, 8.0));
}

#[test]
fn cancellation_stops_inside_a_tile_before_publishing() {
    let rect = Rect::new(0, 0, 16, 16);
    let s = source(rect, PixelFormat::RGBA8);
    let src = Image::read(&s, rect);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let checks = std::sync::atomic::AtomicUsize::new(0);
    let cancel = || checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 10;
    assert!(exact::run(&src, rect, &ctx, 150.0, 30.0, 8.0, &Interrupt::cancel_only(&cancel)).is_none());
    assert_eq!(src, Image::read(&s, rect));
}

#[test]
#[ignore = "release full-operation baseline/candidate comparison; run alone"]
fn unsharp_performance() {
    let number = |name: &str, default: i32| std::env::var(name).ok().and_then(|s| s.parse::<i32>().ok()).unwrap_or(default);
    let (w, h, reps) = (number("PHOTOCRAFT_UNSHARP_WIDTH", 1500), number("PHOTOCRAFT_UNSHARP_HEIGHT", 1000), number("PHOTOCRAFT_UNSHARP_REPS", 5));
    assert!((1..=8192).contains(&w) && (1..=8192).contains(&h) && (1..=15).contains(&reps));
    let depth = match number("PHOTOCRAFT_UNSHARP_DEPTH", 8) {
        8 => SampleType::U8,
        16 => SampleType::U16,
        32 => SampleType::F32,
        _ => panic!("depth"),
    };
    let area = Rect::new(0, 0, w, h);
    let channels = number("PHOTOCRAFT_UNSHARP_CHANNELS", 4);
    let (mode, alpha) = match channels {
        1 => (ColorMode::Grayscale, false),
        2 => (ColorMode::Grayscale, true),
        3 => (ColorMode::Rgb, false),
        4 => (ColorMode::Rgb, true),
        5 => (ColorMode::Cmyk, true),
        _ => panic!("channels 1..5"),
    };
    let surface = source(area, PixelFormat::new(mode, depth, alpha));
    let measure = std::env::var("PHOTOCRAFT_UNSHARP_MODE").unwrap_or_else(|_| "paired".into());
    assert!(matches!(measure.as_str(), "paired" | "reference" | "candidate"));
    let cases = std::env::var("PHOTOCRAFT_UNSHARP_CASES").unwrap_or_else(|_| "0.6:150:0,3:150:8,10:300:16,30:150:0".into());
    for case in cases.split(',') {
        let values: Vec<f32> = case.split(':').map(|v| v.parse().unwrap()).collect();
        let (radius, amount, threshold) = (values[0], values[1], values[2]);
        let p = crate::FilterParams::UnsharpMask { amount, radius, threshold };
        let tile = crate::auto_tile(&p, area);
        let before = || apply_reference(&surface, &p, area, area, None, Some(area), tile);
        // Isolate the streamed exact path from the new adaptive FFT dispatcher.
        let after =
            || crate::apply_tiled_with_impl(&surface, &p, area, area, None, tile, Some(area), &Interrupt::NONE, crate::ApplyQuality::Reference).unwrap();
        if measure != "paired" {
            let f = if measure == "reference" { &before as &dyn Fn() -> Surface } else { &after as &dyn Fn() -> Surface };
            let mut times = Vec::new();
            for rep in 0..reps + 2 {
                let start = Instant::now();
                let output = f();
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(output);
                if rep >= 2 {
                    times.push(ms);
                }
            }
            println!(
                "{}",
                serde_json::json!({"mode":measure,"width":w,"height":h,"channels":channels,"depth":number("PHOTOCRAFT_UNSHARP_DEPTH",8),"radius":radius,"amount":amount,"threshold":threshold,"workers":workers(),"runs_ms":times})
            );
            continue;
        }
        for _ in 0..2 {
            std::hint::black_box(before());
            std::hint::black_box(after());
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for rep in 0..reps {
            let timed = |f: &dyn Fn() -> Surface| {
                let start = Instant::now();
                let s = f();
                (s, start.elapsed().as_secs_f64() * 1000.0)
            };
            let ((old, old_ms), (new, new_ms)) = if rep % 2 == 0 {
                (timed(&before), timed(&after))
            } else {
                let b = timed(&after);
                (timed(&before), b)
            };
            assert_eq!(old.to_interleaved(area), new.to_interleaved(area));
            a.push(old_ms);
            b.push(new_ms);
        }
        let median = |v: &[f64]| {
            let mut v = v.to_vec();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        println!(
            "{}",
            serde_json::json!({"width":w,"height":h,"channels":channels,"depth":number("PHOTOCRAFT_UNSHARP_DEPTH",8),"radius":radius,"amount":amount,"threshold":threshold,"workers":workers(),"before_ms":a,"after_ms":b,"before_median_ms":median(&a),"after_median_ms":median(&b),"speedup":median(&a)/median(&b),"max_error":0})
        );
    }
}

#[test]
#[ignore = "unchanged-filter stage profile; run alone in release"]
fn unsharp_baseline_profile() {
    let out = Rect::new(0, 0, 256, 256);
    for radius in [0.6, 3.0, 10.0, 30.0] {
        let reach = (radius * 3.0_f32).ceil() as i32 + 1;
        let s = source(out.inflate(reach), PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let src = Image::read(&s, out.inflate(reach));
        let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha: true };
        let k = reference::gaussian_kernel(radius);
        let mut times = [0.0; 4];
        for _ in 0..20 {
            let start = Instant::now();
            std::hint::black_box(reference::gaussian_kernel(radius));
            times[0] += start.elapsed().as_secs_f64();
            let start = Instant::now();
            let bl = reference::conv_sep(&src, out, &k, &k, true);
            times[1] += start.elapsed().as_secs_f64();
            let start = Instant::now();
            let mut res = src.crop(out);
            for (px, b) in res.as_chunks_mut::<4>().0.iter_mut().zip(bl.as_chunks::<4>().0) {
                if px[3] <= 0.0 {
                    continue;
                }
                for c in 0..3 {
                    let d = px[c] - b[c];
                    if d.abs() + 1e-6 >= 8.0 / 255.0 {
                        px[c] += 1.5 * d;
                    }
                }
            }
            std::hint::black_box(res);
            times[2] += start.elapsed().as_secs_f64();
            let start = Instant::now();
            std::hint::black_box(reference::unsharp(&src, out, &ctx, 150.0, radius, 8.0));
            times[3] += start.elapsed().as_secs_f64();
        }
        println!(
            "{}",
            serde_json::json!({"baseline_tile_radius":radius,"kernel_ms":times[0]*50.0,"convolution_ms":times[1]*50.0,"crop_blend_ms":times[2]*50.0,"total_kernel_ms":times[3]*50.0})
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn wide_sharpening_stripes_reuse_the_same_exact_rows_at_clamped_edges() {
    // Negative origins, a short last band, and stripes meeting both sides of
    // the image exercise where halo rows are reused or repeated.
    let extent = Rect::new(-73, -51, 951, 973);
    let mut surface = source(extent, PixelFormat::RGBA32F);
    // Include a fully opaque stripe: its blurred alpha is the sequential
    // kernel sum in both directions, which is not necessarily exactly one.
    surface.fill_rect(Rect::new(extent.x0, extent.y0, 200, extent.y1), &[0.43, 0.62, 0.51, 1.0]);
    surface.fill_rect(Rect::new(-55, 107, -23, 211), &[0.58, 0.39, 0.79, 1.0]);
    let radius = 57.25;
    let reach = (3.0_f32 * radius).ceil() as i32;
    let plan = exact::stripe::Plan::new(radius, extent, extent).unwrap();
    let ctx = Ctx { bounds: extent, mode: ColorMode::Rgb, alpha: true };
    for rect in [Rect::new(-73, -51, -54, 271), Rect::new(211, 198, 237, 551), Rect::new(932, 590, 951, 973)] {
        let src = Image::read_clamped(&surface, rect.inflate(reach), extent);
        let expected = smart_with(&src, rect, &ctx, 435.0, radius, 67.0, &Interrupt::NONE).unwrap();
        let (originals, actual) = plan.run(&surface, rect, &Interrupt::NONE, smart_combine(435.0, 67.0)).unwrap();
        same_bits(&originals.data, &src.crop(rect));
        same_bits(&actual, &expected);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn preview_tiles_share_the_same_blur_across_partial_cells_and_clamped_image_edges() {
    let extent = Rect::new(-73, -51, 951, 973);
    let surface = source(extent, PixelFormat::RGBA16);
    for radius in [16.25, 64.0] {
        let scale = preview::scale(radius).unwrap();
        let plan = preview::shared::Grid::prepare(&surface, extent, extent, radius, scale, &Interrupt::NONE).unwrap();
        for rect in [Rect::new(-73, -51, -38, -24), Rect::new(77, 195, 108, 247), Rect::new(927, 958, 951, 973)] {
            let reach = exact::halo(radius) + preview::halo(scale);
            let src = Image::read_clamped(&surface, rect.inflate(reach), extent);
            let combine = smart_combine(435.0, 67.0);
            let expected = preview::run(&src, rect, true, radius, scale, &Interrupt::NONE, &combine).unwrap();
            let actual = plan.render(&Image::read(&surface, rect), rect, true, &Interrupt::NONE, combine).unwrap();
            same_bits(&actual, &expected);
        }
    }
}

// The plans only exist for areas of at least 1024 px on the shorter side, so the smaller
// dispatcher tests never reach them. Check the tiled result of such an area against the
// per-tile kernels over rectangles that straddle the stripe and tile seams.
#[test]
fn large_smart_sharpen_areas_match_the_per_tile_kernels_across_stripe_and_tile_seams() {
    let extent = Rect::new(-37, -29, 1003, 1011);
    let surface = source(extent, PixelFormat::RGBA32F);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(extent, &[0.4]);
    selection.fill_rect(Rect::new(60, -29, 300, 700), &[1.0]);
    let ctx = Ctx { bounds: extent, mode: ColorMode::Rgb, alpha: true };
    // The native exact path works in stripes this wide.
    let stripe = 128;
    let seams = [
        Rect::new(extent.x0 + stripe - 9, extent.y0, extent.x0 + stripe + 11, extent.y0 + 40),
        Rect::new(extent.x0 + 3 * stripe - 5, 500, extent.x0 + 3 * stripe + 7, 530),
        Rect::new(extent.x1 - 30, extent.y1 - 30, extent.x1, extent.y1),
        Rect::new(extent.x0 + 1024 - 12, extent.y0 + 1024 - 12, extent.x0 + 1024 + 12, extent.y1),
        Rect::new(50, 40, 320, 80),
    ];
    let params = |radius| crate::FilterParams::SmartSharpen { amount: 435.0, radius, reduce_noise: 67.0 };
    let mixed = |mut data: Vec<f32>, rect: Rect, src: &Image| {
        crate::mix_selection(&mut data, rect, &selection, src, true);
        data
    };

    let radius = 24.0;
    let exact = crate::try_apply_in_with(&surface, &params(radius), extent, extent, Some(&selection), extent, &Interrupt::NONE).unwrap();
    for rect in seams {
        let src = Image::read_clamped(&surface, rect.inflate(exact::halo(radius)), extent);
        let expected = mixed(smart_with(&src, rect, &ctx, 435.0, radius, 67.0, &Interrupt::NONE).unwrap(), rect, &src);
        same_bits(&exact.read_region(rect), &expected);
    }

    for radius in [24.0, 40.0] {
        let scale = preview::scale(radius).unwrap();
        let quick = crate::try_apply_preview_in_with(&surface, &params(radius), extent, extent, Some(&selection), extent, &Interrupt::NONE).unwrap();
        for rect in seams {
            let src = Image::read_clamped(&surface, rect.inflate(exact::halo(radius) + preview::halo(scale)), extent);
            let combine = smart_combine(435.0, 67.0);
            let expected = mixed(preview::run(&src, rect, true, radius, scale, &Interrupt::NONE, &combine).unwrap(), rect, &src);
            same_bits(&quick.read_region(rect), &expected);
        }
    }
}

#[test]
fn filter_halos_repeat_the_nearest_source_sample_including_corners() {
    let extent = Rect::new(-3, -2, 7, 5);
    for format in [PixelFormat::GRAY8, PixelFormat::RGBA32F] {
        let surface = source(extent, format);
        let original = Image::read(&surface, extent);
        for rect in [extent.inflate(4), Rect::new(-6, -7, -2, -1), Rect::new(6, 4, 13, 9)] {
            let halo = Image::read_clamped(&surface, rect, extent);
            for y in rect.y0..rect.y1 {
                for x in rect.x0..rect.x1 {
                    same_bits(halo.px(x, y), original.px(x.clamp(extent.x0, extent.x1 - 1), y.clamp(extent.y0, extent.y1 - 1)));
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn wide_unsharp_stripes_preserve_threshold_decisions_at_the_canvas_edge() {
    let extent = Rect::new(-10, -20, 1021, 1004);
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    surface.fill_rect(extent, &[0.8, 0.1, 0.4, 1.0]);
    // End on a partial stripe. Its halo spans both opaque and translucent rows.
    let out = Rect::new(1014, 995, extent.x1, extent.y1);
    surface.fill_rect(out, &[0.1, 0.15, 0.9, 0.5]);
    let radius = 100.25;
    let params = crate::FilterParams::UnsharpMask { amount: 150.0, radius, threshold: 127.5 };
    let plan = prepared::Prepared::new(&surface, extent, extent, &params, None, None, &Interrupt::NONE).unwrap();
    let (original, actual) = plan.render(&surface, out, &Interrupt::NONE).unwrap();
    let src = Image::read_clamped(&surface, out.inflate(exact::halo(radius)), extent);
    let ctx = Ctx { bounds: extent, mode: ColorMode::Rgb, alpha: true };
    let expected = reference::unsharp(&src, out, &ctx, 150.0, radius, 127.5);
    assert!(actual[0] < original.data[0]);
    assert_eq!(actual[1], original.data[1]);
    same_bits(&actual, &expected);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn integer_unsharp_matches_the_reference_across_a_threshold_jump() {
    let extent = Rect::new(-523, -514, 502, 510);
    let out = Rect::new(-3, -2, 4, 3);
    let radius = 65.25;
    let kernel = reference::gaussian_kernel(radius);
    let ctx = Ctx { bounds: extent, mode: ColorMode::Rgb, alpha: true };
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        let mut surface = Surface::new(fmt);
        surface.fill_rect(extent, &[0.04, 0.96, 0.5, 0.8]);
        surface.fill_rect(out, &[0.94, 0.06, 0.45, 0.5]);
        surface.fill_rect(Rect::new(0, 0, 1, 1), &[0.2, 0.4, 0.6, 0.0]);
        let src = Image::read_clamped(&surface, out.inflate(exact::halo(radius)), extent);
        let blurred = reference::conv_sep(&src, out, &kernel, &kernel, true);
        let original = src.crop(out);
        let jump = (original[0] - blurred[0]).abs() * 255.0;
        for threshold in [170.0, jump - 0.01, jump + 0.01] {
            let params = crate::FilterParams::UnsharpMask { amount: 200.0, radius, threshold };
            let plan = prepared::Prepared::new(&surface, extent, extent, &params, None, None, &Interrupt::NONE).unwrap();
            let (_, actual) = plan.render(&surface, out, &Interrupt::NONE).unwrap();
            let expected = reference::unsharp_from_blur(&src, out, &ctx, 200.0, threshold, &blurred);
            let encode = |data: &[f32]| {
                let mut dst = Surface::new(fmt);
                dst.write_region(out, data);
                dst.to_interleaved(out)
            };
            assert_eq!(encode(&actual), encode(&expected));
            assert_eq!(actual[0] > original[0], threshold < jump);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn wide_unsharp_reserves_bounds_only_for_integer_clipping() {
    // Large global pools can exceed the grid cap and exercise only the exact fallback.
    let pool = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap();
    pool.install(|| {
        let canvas = Rect::new(0, 0, 6000, 4000);
        let estimate = |format, amount, threshold| {
            let params = crate::FilterParams::UnsharpMask { amount, radius: 304.2, threshold };
            crate::working_bytes_for_surface(&params, canvas, canvas, &Surface::new(format), canvas, None)
        };
        let exact = estimate(PixelFormat::RGBA8, 150.0, 10.0);
        assert!(estimate(PixelFormat::RGBA8, 500.0, 213.7) > exact);
        assert_eq!(estimate(PixelFormat::RGBA32F, 500.0, 213.7), exact);
        assert_eq!(estimate(PixelFormat::RGBA16, 0.0, 255.0), exact);
        let params = crate::FilterParams::UnsharpMask { amount: 500.0, radius: 304.2, threshold: 213.7 };
        let surface = Surface::new(PixelFormat::RGBA8);
        let selection = Surface::new(PixelFormat::GRAY8);
        assert_eq!(crate::working_bytes_for_surface(&params, canvas, canvas, &surface, canvas, Some(&selection)), exact);
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn wide_unsharp_admission_charges_stripes_only_with_a_clamped_rgba_plan() {
    let canvas = Rect::new(0, 0, 6000, 4000);
    let params = crate::FilterParams::UnsharpMask { amount: 500.0, radius: 304.2, threshold: 213.7 };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap();
    pool.install(|| {
        let estimate = |format, area| crate::working_bytes_for_surface(&params, area, canvas, &Surface::new(format), canvas, None);
        let squares = crate::working_bytes_in(&params, canvas, canvas, 4, canvas);
        let stripes = estimate(PixelFormat::RGBA8, canvas.inflate(1000));
        assert!(stripes < squares);
        assert!(stripes >= 8 * exact::stripe::WIDTH as u64 * canvas.height() as u64 * 4 * 4);
        assert_eq!(estimate(PixelFormat::new(ColorMode::Cmyk, SampleType::U8, false), canvas), squares);
        let small = Rect::new(0, 0, 512, 512);
        assert_eq!(estimate(PixelFormat::RGBA8, small), crate::working_bytes_in(&params, small, canvas, 4, canvas));
    });
}
