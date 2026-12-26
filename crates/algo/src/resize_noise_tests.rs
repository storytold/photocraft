use super::*;
use crate::resample::{Resample, resize_surface_in_canvas};
use photocraft_color::{ColorMode, PixelFormat, SampleType};

const BUDGET: usize = 128 * 1024 * 1024;

fn formats() -> impl Iterator<Item = PixelFormat> {
    [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab]
        .into_iter()
        .flat_map(|mode| SampleType::ALL.into_iter().map(move |sample| PixelFormat::new(mode, sample, true)))
}

fn noise(format: PixelFormat, area: Rect) -> Surface {
    let mut surface = Surface::new(format);
    let mut samples = Vec::new();
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            for channel in 0..format.mode.color_channels() {
                samples.push(if (x + y + channel as i32) % 2 == 0 { 0.25 } else { 0.75 });
            }
            if format.alpha {
                samples.push(1.0);
            }
        }
    }
    surface.try_write_region(area, &samples).unwrap();
    surface
}

fn bits(surface: &Surface, area: Rect) -> Vec<u32> {
    surface.try_read_region(area).unwrap().into_iter().map(f32::to_bits).collect()
}

#[test]
fn zero_returns_the_exact_existing_preserve_details_result_without_a_budget() {
    for format in formats() {
        let input = noise(format, Rect::new(0, 0, 4, 4));
        let resized = resize_surface_in_canvas(&input, 2.0, 2.0, Resample::PreserveDetails, Rect::new(0, 0, 4, 4));
        let area = Rect::new(0, 0, 8, 8);
        let expected = bits(&resized, area);
        let generation = resized.generation();
        let output = reduce_noise(resized, area, 0, 0, &Interrupt::NONE).unwrap();
        assert_eq!(output.generation(), generation, "{format:?}");
        assert_eq!(output.format(), format);
        assert_eq!(bits(&output, area), expected, "{format:?}");
    }
}

#[test]
fn increasing_amount_reduces_flat_patch_variance_in_each_native_model_and_depth() {
    let area = Rect::new(0, 0, 32, 32);
    for format in formats() {
        let source = noise(format, area);
        let mut previous = f64::INFINITY;
        for amount in [0, 25, 50, 100] {
            let output = reduce_noise(source.clone(), area, amount, BUDGET, &Interrupt::NONE).unwrap();
            let samples = output.try_read_region(Rect::new(2, 2, 30, 30)).unwrap();
            let variance: f64 = samples.chunks_exact(format.channels()).map(|p| (f64::from(p[0]) - 0.5).powi(2)).sum();
            assert!(variance < previous, "{format:?} amount {amount}: {variance} >= {previous}");
            previous = variance;
            assert_eq!(output.format(), format);
        }
    }
}

#[test]
fn alpha_and_fully_transparent_hidden_colours_are_unchanged() {
    let area = Rect::new(0, 0, 8, 8);
    for format in formats() {
        let mut source = noise(format, area);
        let mut samples = source.try_read_region(area).unwrap();
        for (i, pixel) in samples.chunks_exact_mut(format.channels()).enumerate() {
            *pixel.last_mut().unwrap() = if i % 3 == 0 { 0.0 } else { (i % 5) as f32 / 4.0 };
        }
        source.try_write_region(area, &samples).unwrap();
        let before = source.try_read_region(area).unwrap();
        let output = reduce_noise(source, area, 100, BUDGET, &Interrupt::NONE).unwrap();
        let after = output.try_read_region(area).unwrap();
        for (before, after) in before.chunks_exact(format.channels()).zip(after.chunks_exact(format.channels())) {
            assert_eq!(before.last().unwrap().to_bits(), after.last().unwrap().to_bits());
            if before.last() == Some(&0.0) {
                assert_eq!(before, after, "hidden colours in {format:?}");
            }
        }
    }
}

#[test]
fn kernel_crosses_a_tile_boundary_and_preserves_pixels_outside_the_requested_area() {
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
    let mut source = Surface::new(format);
    source.write_pixel(255, 10, &[1.0]);
    source.write_pixel(-300, -300, &[0.75]);
    let outside = bits(&source, Rect::new(-301, -301, -298, -298));
    let output = reduce_noise(source, Rect::new(0, 0, 512, 32), 100, BUDGET, &Interrupt::NONE).unwrap();
    assert_eq!(output.try_read_region(Rect::new(254, 9, 257, 12)).unwrap(), [0.0625, 0.125, 0.0625, 0.125, 0.25, 0.125, 0.0625, 0.125, 0.0625]);
    assert_eq!(bits(&output, Rect::new(-301, -301, -298, -298)), outside);
}

#[test]
fn sparse_distant_tiles_do_not_materialize_the_gap_or_change_the_default() {
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
    let mut source = Surface::with_default(format, &[0.125]);
    source.write_pixel(-1_000_000, 10, &[1.0]);
    source.write_pixel(1_000_000, 10, &[1.0]);
    let output = reduce_noise(source, Rect::new(-1_000_010, 0, 1_000_010, 32), 100, BUDGET, &Interrupt::NONE).unwrap();
    assert!(output.tile_count() <= 18);
    assert!(output.tile(TileCoord::new(0, 0)).is_none());
    assert_eq!(output.default_pixel(), [0.125]);
    assert_eq!(output.try_read_region(Rect::new(0, 10, 1, 11)).unwrap(), [0.125]);
}

#[test]
fn budget_invalid_amount_and_cancellation_refuse_before_publication() {
    let area = Rect::new(0, 0, 8, 8);
    let source = noise(PixelFormat::RGBA8, area);
    let expected = bits(&source, area);
    assert!(matches!(reduce_noise(source.clone(), area, 101, BUDGET, &Interrupt::NONE), Err(Error::InvalidAmount)));
    assert!(matches!(reduce_noise(source.clone(), area, 50, 0, &Interrupt::NONE), Err(Error::BudgetExceeded { .. })));
    let interrupt = Interrupt::new(&|| true, &|_| {});
    assert!(matches!(reduce_noise(source.clone(), area, 50, BUDGET, &interrupt), Err(Error::Cancelled)));
    assert_eq!(bits(&source, area), expected);
}

#[test]
fn finite_float_colour_values_outside_unit_range_are_not_clamped() {
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
    let mut source = Surface::with_default(format, &[2.0]);
    source.write_pixel(2, 2, &[4.0]);
    let output = reduce_noise(source, Rect::new(0, 0, 5, 5), 100, BUDGET, &Interrupt::NONE).unwrap();
    assert_eq!(output.try_read_region(Rect::new(2, 2, 3, 3)).unwrap(), [2.5]);
}

#[test]
fn extreme_valid_coordinates_keep_the_fixed_halo_bounded() {
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
    for area in [Rect::new(i32::MAX - 4, 0, i32::MAX, 4), Rect::new(i32::MIN, 0, i32::MIN + 4, 4)] {
        let mut source = Surface::new(format);
        source.write_pixel(area.x0 + 1, 1, &[1.0]);
        let output = reduce_noise(source, area, 100, BUDGET, &Interrupt::NONE).unwrap();
        assert_eq!(output.try_read_region(Rect::new(area.x0 + 1, 1, area.x0 + 2, 2)).unwrap(), [0.25]);
        assert!(output.tile_count() <= 9);
    }
}

#[test]
fn dense_overlapping_neighbours_fit_a_budget_that_refuses_sparse_output_tiles() {
    let format = PixelFormat::RGBA8;
    let budget = 2 * 1024 * 1024;
    let mut dense = Surface::with_default(format, &[0.5, 0.5, 0.5, 1.0]);
    for (x, y) in [(128, 128), (384, 128), (128, 384), (384, 384)] {
        dense.write_pixel(x, y, &[0.75, 0.75, 0.75, 1.0]);
    }
    // Four unique output tiles fit. Charging all 36 planned coordinates as output
    // storage would reject this ordinary dense case at the same depth and budget.
    let output = reduce_noise(dense, Rect::new(0, 0, 512, 512), 50, budget, &Interrupt::NONE).unwrap();
    assert_eq!(output.tile_count(), 4);
    let mut sparse = Surface::with_default(format, &[0.5, 0.5, 0.5, 1.0]);
    for (x, y) in [(-1024, -1024), (1024, -1024), (-1024, 1024), (1024, 1024)] {
        sparse.write_pixel(x, y, &[0.75, 0.75, 0.75, 1.0]);
    }
    assert!(matches!(reduce_noise(sparse, Rect::new(-2048, -2048, 2048, 2048), 50, budget, &Interrupt::NONE), Err(Error::BudgetExceeded { .. })));
}

#[test]
fn reused_neighbours_preserve_nonfinite_centres_and_exclude_values_per_channel() {
    let mut source = Surface::with_default(PixelFormat::RGBA32F, &[2.0, 4.0, 6.0, 1.0]);
    let nan = f32::from_bits(0x7fc0_1234);
    source.write_pixel(0, 0, &[nan, f32::INFINITY, f32::NEG_INFINITY, 1.0]);
    source.write_pixel(7, 7, &[8.0, 9.0, 10.0, f32::INFINITY]);
    source.write_pixel(6, 0, &[nan, 2.0, 3.0, 0.0]);
    source.write_pixel(2, 2, &[0.0, 0.0, 0.0, 1.0]);
    source.write_pixel(1, 2, &[nan, 8.0, 12.0, 1.0]);
    source.write_pixel(3, 2, &[8.0, f32::INFINITY, 12.0, 0.0]);
    let preserved: Vec<_> = [(0, 0), (7, 7), (6, 0)].into_iter().map(|(x, y)| bits(&source, Rect::new(x, y, x + 1, y + 1))).collect();
    let output = reduce_noise(source, Rect::new(0, 0, 8, 8), 100, BUDGET, &Interrupt::NONE).unwrap();
    for ((x, y), expected) in [(0, 0), (7, 7), (6, 0)].into_iter().zip(preserved) {
        assert_eq!(bits(&output, Rect::new(x, y, x + 1, y + 1)), expected);
    }
    let centre = output.try_read_region(Rect::new(2, 2, 3, 3)).unwrap();
    // The left neighbour's invalid red excludes only its red weight. Its green/blue
    // still contribute. The right neighbour has no coverage, excluding every channel.
    assert_eq!(centre, [(4.0f64 / 3.0) as f32, (24.0f64 / 7.0) as f32, (36.0f64 / 7.0) as f32, 1.0]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn bounded_batches_are_deterministic_across_native_depths_and_worker_counts() {
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let several = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    // Cross both patch and tile boundaries, with more patches than one native batch.
    let area = Rect::new(-4, 240, 132, 338);
    for format in formats().flat_map(|format| [format, PixelFormat { alpha: false, ..format }]) {
        let mut source = noise(format, area);
        let mut samples = source.try_read_region(area).unwrap();
        for (i, pixel) in samples.chunks_exact_mut(format.channels()).enumerate() {
            if format.alpha {
                *pixel.last_mut().unwrap() = if i % 7 == 0 { 0.0 } else { (i % 5) as f32 / 4.0 };
            }
            if format.sample == SampleType::F32 && i % 19 == 0 {
                pixel[0] = f32::from_bits(0x7fc0_1234);
            }
        }
        source.try_write_region(area, &samples).unwrap();
        source.write_pixel(100_000, -100_000, &vec![0.25; format.channels()]);
        let original = bits(&source, area);
        let generation = source.generation();
        for amount in [1, 50, 100] {
            let serial = one.install(|| reduce_noise(source.clone(), area, amount, BUDGET, &Interrupt::NONE)).unwrap();
            let parallel = several.install(|| reduce_noise(source.clone(), area, amount, BUDGET, &Interrupt::NONE)).unwrap();
            assert_eq!(bits(&parallel, area), bits(&serial, area), "{format:?}, amount {amount}");
            assert_eq!(parallel.tile_count(), serial.tile_count());
            assert_eq!(parallel.default_pixel(), serial.default_pixel());
            assert_eq!(bits(&parallel, Rect::new(100_000, -100_000, 100_001, -99_999)), bits(&serial, Rect::new(100_000, -100_000, 100_001, -99_999)));
        }
        assert_eq!(source.generation(), generation);
        assert_eq!(bits(&source, area), original, "COW source: {format:?}");
    }
}

#[test]
fn concurrent_scratch_is_admitted_before_the_cow_clone() {
    let area = Rect::new(0, 0, 128, 128);
    let source = noise(PixelFormat::RGBA8, area);
    let original = bits(&source, area);
    let required = workspace_bytes(1, 1, source.format()).unwrap();
    let output_tile = (TILE_SIZE as usize).pow(2) * source.format().bytes_per_pixel();
    let result_pixels_per_worker = 64 * 64 * source.channels() * std::mem::size_of::<f32>();
    assert!(required > output_tile + BATCH * result_pixels_per_worker, "admission must also cover each worker's input and bookkeeping");
    assert!(
        matches!(reduce_noise(source.clone(), area, 100, required - 1, &Interrupt::NONE), Err(Error::BudgetExceeded { required: actual, .. }) if actual == required)
    );
    assert_eq!(bits(&source, area), original);
    let output = reduce_noise(source, area, 100, required, &Interrupt::NONE).unwrap();
    assert_eq!(output.format(), PixelFormat::RGBA8);
}

#[test]
fn cancellation_inside_a_batch_leaves_the_original_surface_unchanged() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let area = Rect::new(0, 0, 256, 256);
    let source = noise(PixelFormat::RGBA32F, area);
    let original = bits(&source, area);
    let checks = AtomicUsize::new(0);
    let cancel = || checks.fetch_add(1, Ordering::Relaxed) >= 32;
    let interrupt = Interrupt::new(&cancel, &|_| {});
    assert!(matches!(reduce_noise(source.clone(), area, 100, BUDGET, &interrupt), Err(Error::Cancelled)));
    assert!(checks.load(Ordering::Relaxed) > 32);
    assert_eq!(bits(&source, area), original);
}

#[test]
fn opaque_f32_impulse_is_blended_with_the_analytic_binomial_kernel() {
    let area = Rect::new(0, 0, 3, 3);
    let format = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true);
    let mut source = Surface::with_default(format, &[0.0, 1.0]);
    source.write_pixel(1, 1, &[1.0, 1.0]);
    let output = reduce_noise(source, area, 50, BUDGET, &Interrupt::NONE).unwrap();
    let values = output.try_read_region(area).unwrap();
    let (pixels, remainder) = values.as_chunks::<2>();
    assert!(remainder.is_empty());
    let grey: Vec<_> = pixels.iter().map(|pixel| pixel[0]).collect();
    // Half the original plus half the binomial spread: centre 4/16, axial 2/16, diagonal 1/16.
    assert_eq!(grey, [1.0 / 32.0, 1.0 / 16.0, 1.0 / 32.0, 1.0 / 16.0, 5.0 / 8.0, 1.0 / 16.0, 1.0 / 32.0, 1.0 / 16.0, 1.0 / 32.0]);
    assert!(pixels.iter().all(|pixel| pixel[1] == 1.0));
}
