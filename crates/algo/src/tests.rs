use super::*;
use photocraft_color::{PixelFormat, SampleType};
mod adversarial_native;
mod ext;
mod mosaic;
mod selection_mix;
mod trace_contour_edge_sides;

#[test]
fn relight_admission_tracks_the_document_dependent_working_set() {
    let params = FilterParams::Relight { angle: 0.0, elevation: 45.0, intensity: 50.0, ambient: 50.0, warmth: 0.0, softness: 100.0 };
    let small = Rect::new(0, 0, 128, 128);
    let large = Rect::new(0, 0, 86400, 43200);
    assert!(working_bytes(&params, small, small, 4) < working_bytes(&params, small, large, 4));
    assert_eq!(working_bytes(&params, Rect::EMPTY, large, 4), 0);
    // A tiny image must not reserve the 256 MiB group budget three times over.
    let tiny = Rect::new(0, 0, 24, 18);
    assert!(working_bytes(&params, tiny, tiny, 4) < 64 << 20, "{}", working_bytes(&params, tiny, tiny, 4));
}

/// Shape Blur admits each worker's f64 prefix sums over its halo-expanded tile, and a custom
/// shape also the kernel mask it keeps for the whole run and its worst-case coverage runs.
#[test]
fn shape_blur_admission_counts_prefix_sums_and_the_retained_kernel() {
    let area = Rect::new(0, 0, 4096, 4096);
    let radius = 100.0f32;
    let plain = FilterParams::ShapeBlur { radius, shape: BlurShape::Circle };
    let Halo::Radius(reach) = plain.halo_for(area) else { panic!("Shape Blur has a radius halo") };
    let threads = rayon::current_num_threads().max(1) as u64;
    let tile = auto_tile(&plain, area) as u64;
    let window = tile + 2 * reach as u64;
    // The source window and output tile each worker holds (4 channels of f32), then its f64
    // prefix sums and row accumulator.
    let windows = (area.size().area() * 16).min(RESULT_BUDGET as u64) * 3 + (window * window + tile * tile) * 16 * threads;
    let prefix = ((window + 1) * (window + 1) + tile) * 4 * 8 * threads;
    // Unresolved, a custom shape holds no kernel yet.
    assert_eq!(working_bytes(&FilterParams::CustomShapeBlur { radius, kernel: None }, area, area, 4), windows + prefix);

    let size = (2 * shape_blur::radius(radius).ceil() as usize + 1) as i32;
    let mask = Image { rect: Rect::new(0, 0, size, size), ch: 1, data: vec![1.0; (size * size) as usize] };
    let custom = FilterParams::CustomShapeBlur { radius, kernel: Some(std::sync::Arc::new(mask)) };
    let kernel = (size * size) as u64 * 4 + shape_blur::max_spans(size as usize) as u64 * 20;
    assert_eq!(working_bytes(&custom, area, area, 4), windows + prefix + kernel);
    // A built-in shape is drawn into such a mask first, from the corners of its pixels.
    assert_eq!(working_bytes(&plain, area, area, 4), windows + prefix + built_in_kernel(radius));
}

/// Lens Flare holds four RGB light buffers of its tile beside the windows, even on a one-channel surface.
#[test]
fn lens_flare_admission_counts_its_four_light_buffers() {
    let area = Rect::new(0, 0, 256, 256);
    let flare = FilterParams::LensFlare { brightness: 230.0, center_x: 0.3, center_y: 0.3, lens: LensType::Zoom };
    // Another filter with the same halo, for the windows alone.
    let plain = FilterParams::Fibers { variance: 16.0, strength: 4.0, seed: 1, foreground: [0.0, 0.0, 0.0, 1.0], background: [1.0; 4] };
    assert!(matches!((plain.halo_for(area), flare.halo_for(area)), (Halo::Radius(0), Halo::Radius(0))));
    assert_eq!(working_bytes(&flare, area, area, 1), working_bytes(&plain, area, area, 1) + 256 * 256 * 48);
    // Four tiles on two workers: each worker holds its own four buffers.
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("thread pool");
    let wide = Rect::new(0, 0, 512, 512);
    let (with, without) = pool.install(|| (working_bytes(&flare, wide, wide, 1), working_bytes(&plain, wide, wide, 1)));
    assert_eq!(with, without + 2 * 256 * 256 * 48);
}

/// Only as many workers as there are tiles hold a tile's windows at once: a 24 MP Shape Blur
/// at radius 500 (24 tiles of 1024 px) counts 24 workers' windows, not one per thread.
#[test]
fn radius_filter_admission_counts_no_more_workers_than_tiles() {
    let area = Rect::new(0, 0, 6000, 4000);
    let plain = FilterParams::ShapeBlur { radius: 500.0, shape: BlurShape::Heart };
    let Halo::Radius(reach) = plain.halo_for(area) else { panic!("Shape Blur has a radius halo") };
    let tile = auto_tile(&plain, area) as u64;
    let tiles = 6000u64.div_ceil(tile) * 4000u64.div_ceil(tile);
    let workers = (rayon::current_num_threads().max(1) as u64).min(tiles);
    let window = tile + 2 * reach as u64;
    let windows = (area.size().area() * 16).min(RESULT_BUDGET as u64) * 3 + (window * window + tile * tile) * 16 * workers;
    let prefix = ((window + 1) * (window + 1) + tile) * 4 * 8 * workers;
    assert_eq!(working_bytes(&plain, area, area, 4), windows + prefix + built_in_kernel(500.0));
    // One tile: one worker, whatever the thread count.
    let small = Rect::new(0, 0, 200, 200);
    let one = FilterParams::ShapeBlur { radius: 10.0, shape: BlurShape::Circle };
    let Halo::Radius(r) = one.halo_for(small) else { panic!("Shape Blur has a radius halo") };
    let t = auto_tile(&one, small) as u64;
    let w = t + 2 * r as u64;
    let single = (small.size().area() * 16).min(RESULT_BUDGET as u64) * 3 + (w * w + t * t) * 16 + ((w + 1) * (w + 1) + t) * 4 * 8;
    assert_eq!(working_bytes(&one, small, small, 4), single + built_in_kernel(10.0));
}

/// Every radius filter but Shape Blur keeps three tile-sized float buffers per worker beside its
/// source window (output plus intermediate passes), and no Shape Blur terms (#11493).
#[test]
fn radius_filter_admission_counts_three_tile_buffers() {
    let area = Rect::new(0, 0, 6000, 4000);
    let blur = FilterParams::GaussianBlur { radius: 10.0 };
    let Halo::Radius(reach) = blur.halo_for(area) else { panic!("Gaussian Blur has a radius halo") };
    let tile = auto_tile(&blur, area) as u64;
    let tiles = 6000u64.div_ceil(tile) * 4000u64.div_ceil(tile);
    let workers = (rayon::current_num_threads().max(1) as u64).min(tiles);
    let window = tile + 2 * reach as u64;
    let windows = (area.size().area() * 16).min(RESULT_BUDGET as u64) * 3 + (window * window + 3 * tile * tile) * 16 * workers;
    assert_eq!(working_bytes(&blur, area, area, 4), windows);
}

/// What drawing a built-in Shape Blur shape holds: its mask and that mask's runs, as for a custom shape, and the corners
/// of its pixels.
fn built_in_kernel(radius: f32) -> u64 {
    let size = 2 * shape_blur::radius(radius).ceil() as usize + 1;
    (size * size * 4 + (size + 1) * (size + 1) + shape_blur::max_spans(size) * 20) as u64
}

/// Issue #11493: Shape Blur radius 500 on 6000 x 4000 peaked at 5.37 GB on a 32-thread machine
/// (24 workers, one per tile). Each worker holds its f32 source window, its f32 output tile and
/// its f64 prefix sums (plus one f64 row): the admission counts exactly that, so the estimate
/// stays above the measured peak and fits the default 8 GiB ceiling, while a run that really
/// needs more than the ceiling is still refused.
#[test]
fn shape_blur_admission_counts_what_each_worker_holds() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(32).build().expect("thread pool");
    let area = Rect::new(0, 0, 6000, 4000);
    let plain = FilterParams::ShapeBlur { radius: 500.0, shape: BlurShape::Heart };
    let Halo::Radius(reach) = plain.halo_for(area) else { panic!("Shape Blur has a radius halo") };
    let tile = auto_tile(&plain, area) as u64;
    assert_eq!(tile, 1024);
    let window = tile + 2 * reach as u64;
    let source = window * window * 4 * 4;
    let output = tile * tile * 4 * 4;
    let prefix = (window + 1) * (window + 1) * 4 * 8;
    let row = tile * 4 * 8;
    let per_worker = source + output + prefix + row;
    let results = (RESULT_BUDGET as u64) * 3;
    let estimate = pool.install(|| working_bytes(&plain, area, area, 4));
    assert_eq!(estimate, results + per_worker * 24 + built_in_kernel(500.0));
    assert!(estimate >= 5_370_000_000, "{estimate}");
    // Room under 8 GiB for the process itself (document, undo, the noise pass before it).
    assert!(estimate < 7 << 30, "{estimate}");
    // 20000 x 20000 at radius 1000 keeps 32 workers on 2048 px tiles busy: far over the ceiling.
    let big = Rect::new(0, 0, 20_000, 20_000);
    let wide = FilterParams::ShapeBlur { radius: 1000.0, shape: BlurShape::Circle };
    assert!(pool.install(|| working_bytes(&wide, big, big, 4)) > 8 << 30);
}

/// Issue #11493 on a many-core host: the engine admits the halo-inflated output area (7002 x 5002
/// for radius 500 on 6000 x 4000, 35 tiles), but the run clips it to the canvas first and only
/// processes 24 tiles. With 64 threads the admission must count those 24 workers, so the
/// repro's estimate fits the default 8 GiB ceiling with the CLI's ~416 MB resident set taken off,
/// whatever the CI host's core count. Runs that really are too big are still refused.
#[test]
fn shape_blur_admission_counts_the_tiles_the_run_processes() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(64).build().expect("thread pool");
    let canvas = Rect::new(0, 0, 6000, 4000);
    let plain = FilterParams::ShapeBlur { radius: 500.0, shape: BlurShape::Heart };
    let area = output_area(&plain, canvas, canvas, None);
    assert_eq!((area.width(), area.height()), (7002, 5002));
    let Halo::Radius(reach) = plain.halo_for(canvas) else { panic!("Shape Blur has a radius halo") };
    let tile = auto_tile(&plain, canvas) as u64;
    let window = tile + 2 * reach as u64;
    let per_worker = (window * window + tile * tile) * 16 + ((window + 1) * (window + 1) + tile) * 4 * 8;
    let results = (RESULT_BUDGET as u64) * 3;
    let estimate = pool.install(|| working_bytes_in(&plain, area, canvas, 4, canvas));
    assert_eq!(estimate, results + per_worker * 24 + built_in_kernel(500.0));
    assert!(estimate < (8u64 << 30) - 416_000_000, "{estimate}");
    // Unclipped, the same run would be charged 35 workers and refused.
    assert_eq!(pool.install(|| working_bytes(&plain, area, canvas, 4)), results + per_worker * 35 + built_in_kernel(500.0));
    // Radius 1000 at 8 channels is still far over a 1 GiB policy.
    let wide = FilterParams::ShapeBlur { radius: 1000.0, shape: BlurShape::Circle };
    let wide_area = output_area(&wide, canvas, canvas, None);
    assert!(pool.install(|| working_bytes_in(&wide, wide_area, canvas, 8, canvas)) > 1 << 30);
}

/// The clipped admission is exactly the admission of the area the run processes, for radius and
/// whole-bounds filters alike: nothing when the area misses the extent, the area itself when the
/// extent holds it, and the overlap otherwise.
#[test]
fn clipped_admission_counts_the_area_inside_the_extent() {
    let canvas = Rect::new(0, 0, 3000, 2000);
    let size = (2 * shape_blur::radius(60.0).ceil() as usize + 1) as i32;
    let mask = Image { rect: Rect::new(0, 0, size, size), ch: 1, data: vec![1.0; (size * size) as usize] };
    let bounds_filter = FilterParams::PolarCoordinates { mode: PolarMode::RectangularToPolar };
    assert_eq!(bounds_filter.halo_for(canvas), Halo::Bounds);
    let filters = [
        FilterParams::GaussianBlur { radius: 40.0 },
        FilterParams::ShapeBlur { radius: 60.0, shape: BlurShape::Circle },
        FilterParams::CustomShapeBlur { radius: 60.0, kernel: Some(std::sync::Arc::new(mask)) },
        bounds_filter,
    ];
    let inside = Rect::new(500, 400, 1500, 1200);
    let straddling = Rect::new(-200, -100, 1000, 900);
    let overlap = Rect::new(0, 0, 1000, 900);
    for p in &filters {
        // Disjoint or empty: the run processes nothing, so admits nothing.
        assert_eq!(working_bytes_in(p, Rect::new(4000, 0, 4500, 500), canvas, 4, canvas), 0, "{p:?}");
        assert_eq!(working_bytes_in(p, Rect::EMPTY, canvas, 4, canvas), 0, "{p:?}");
        assert_eq!(working_bytes_in(p, inside, canvas, 4, Rect::EMPTY), 0, "{p:?}");
        // Inside the extent, or an extent larger than the area: unchanged.
        assert_eq!(working_bytes_in(p, inside, canvas, 4, canvas), working_bytes(p, inside, canvas, 4), "{p:?}");
        assert_eq!(working_bytes_in(p, canvas, canvas, 4, canvas.inflate(5000)), working_bytes(p, canvas, canvas, 4), "{p:?}");
        // Straddling: the overlap.
        assert_eq!(working_bytes_in(p, straddling, canvas, 4, canvas), working_bytes(p, overlap, canvas, 4), "{p:?}");
        assert!(working_bytes_in(p, straddling, canvas, 4, canvas) > 0, "{p:?}");
    }
}

/// A custom shape holds the same single output tile as a built-in one through the clipped path
/// (plus its kernel), and the row accumulator is one tile row of f64 at the largest tile
/// [`auto_tile`] makes (2048 px; `shape_blur::Prepared::checked_run` allocates `tile × channels`).
#[test]
fn custom_shape_blur_admission_counts_one_tile_buffer_at_the_largest_tile() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("thread pool");
    let canvas = Rect::new(0, 0, 9000, 9000);
    let radius = 1000.0f32;
    let plain = FilterParams::ShapeBlur { radius, shape: BlurShape::Circle };
    let tile = auto_tile(&plain, canvas) as u64;
    assert_eq!(tile, 2048);
    let Halo::Radius(reach) = plain.halo_for(canvas) else { panic!("Shape Blur has a radius halo") };
    let window = tile + 2 * reach as u64;
    let per_worker = (window * window + tile * tile) * 16 + ((window + 1) * (window + 1) + tile) * 4 * 8;
    let results = (RESULT_BUDGET as u64) * 3;
    let area = output_area(&plain, canvas, canvas, None);

    let size = (2 * shape_blur::radius(radius).ceil() as usize + 1) as i32;
    let mask = Image { rect: Rect::new(0, 0, size, size), ch: 1, data: vec![1.0; (size * size) as usize] };
    let custom = FilterParams::CustomShapeBlur { radius, kernel: Some(std::sync::Arc::new(mask)) };
    let kernel = (size * size) as u64 * 4 + shape_blur::max_spans(size as usize) as u64 * 20;
    assert_eq!(pool.install(|| working_bytes_in(&custom, area, canvas, 4, canvas)), results + per_worker * 4 + kernel);
    assert_eq!(pool.install(|| working_bytes_in(&plain, area, canvas, 4, canvas)), results + per_worker * 4 + built_in_kernel(radius));
}

fn fmt(s: SampleType) -> PixelFormat {
    PixelFormat::new(ColorMode::Rgb, s, true)
}

/// Deterministic test image over `r`.
fn pattern(s: SampleType, r: Rect) -> Surface {
    let mut surf = Surface::new(fmt(s));
    let mut v = Vec::new();
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            v.extend_from_slice(&[((x * 7 + y * 3) % 64) as f32 / 63.0, ((x * x + y) % 50) as f32 / 49.0, (y % 9) as f32 / 8.0, 1.0]);
        }
    }
    surf.write_region(r, &v);
    surf
}

fn flat(s: SampleType, r: Rect, px: [f32; 4]) -> Surface {
    let mut surf = Surface::new(fmt(s));
    surf.fill_rect(r, &px);
    surf
}

const R: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 30 };

fn run(s: &Surface, p: &FilterParams) -> Surface {
    let area = output_area(p, s.content_bounds(), R, None);
    apply(s, p, area, R, None)
}

fn all_filters() -> Vec<FilterParams> {
    vec![
        FilterParams::GaussianBlur { radius: 2.5 },
        FilterParams::GaussianBlur { radius: 9.0 },
        FilterParams::BoxBlur { radius: 2.0 },
        FilterParams::BoxBlur { radius: 6.0 },
        FilterParams::MotionBlur { angle: 30.0, distance: 7.0 },
        FilterParams::RadialBlur { amount: 20.0, method: RadialMethod::Spin, quality: RadialQuality::Good, center_x: 0.5, center_y: 0.5 },
        FilterParams::RadialBlur { amount: 30.0, method: RadialMethod::Zoom, quality: RadialQuality::Good, center_x: 0.3, center_y: 0.6 },
        FilterParams::SurfaceBlur { radius: 3.0, threshold: 20.0 },
        FilterParams::UnsharpMask { amount: 150.0, radius: 1.5, threshold: 2.0 },
        FilterParams::SmartSharpen { amount: 100.0, radius: 1.0, reduce_noise: 20.0 },
        FilterParams::HighPass { radius: 3.0 },
        FilterParams::AddNoise { amount: 25.0, distribution: Distribution::Gaussian, monochromatic: false, seed: 3 },
        FilterParams::AddNoise { amount: 25.0, distribution: Distribution::Uniform, monochromatic: true, seed: 3 },
        FilterParams::AddNoise { amount: 25.0, distribution: Distribution::Gaussian, monochromatic: true, seed: 3 },
        FilterParams::Median { radius: 2.0 },
        FilterParams::DustAndScratches { radius: 2.0, threshold: 10.0 },
        FilterParams::Minimum { radius: 1.0, preserve: Preserve::Squareness },
        FilterParams::Maximum { radius: 2.0, preserve: Preserve::Squareness },
        FilterParams::Minimum { radius: 2.5, preserve: Preserve::Roundness },
        FilterParams::Maximum { radius: 3.0, preserve: Preserve::Roundness },
        FilterParams::Offset { horizontal: 7, vertical: -3, undefined: UndefinedAreas::Wrap },
        FilterParams::Mosaic { cell_size: 6.0 },
        FilterParams::Emboss { angle: 135.0, height: 2.0, amount: 100.0 },
        FilterParams::Blur { transparency_locked: false },
        FilterParams::Blur { transparency_locked: true },
        FilterParams::FindEdges,
        FilterParams::Solarize,
        FilterParams::Invert,
        FilterParams::Desaturate,
        FilterParams::Twirl { angle: 90.0 },
        FilterParams::Pinch { amount: 50.0 },
        FilterParams::Spherize { amount: -60.0, mode: SpherizeMode::HorizontalOnly },
        FilterParams::Wave {
            generators: 3,
            wavelength_min: 5.0,
            wavelength_max: 20.0,
            amplitude_min: 1.0,
            amplitude_max: 4.0,
            wave_type: WaveType::Triangle,
            undefined: UndefinedAreas::Repeat,
            seed: 9,
        },
        FilterParams::Ripple { amount: 200.0, size: RippleSize::Small },
        FilterParams::PolarCoordinates { mode: PolarMode::RectangularToPolar },
        FilterParams::PolarCoordinates { mode: PolarMode::PolarToRectangular },
    ]
}

#[test]
fn radial_blur_quality_defaults_for_older_serialized_parameters() {
    let params = serde_json::json!({
        "filter": "radialBlur",
        "amount": 20.0,
        "method": "spin",
        "centerX": 0.5,
        "centerY": 0.5
    });
    let decoded: FilterParams = serde_json::from_value(params).unwrap();
    assert_eq!(decoded, FilterParams::RadialBlur { amount: 20.0, method: RadialMethod::Spin, quality: RadialQuality::Good, center_x: 0.5, center_y: 0.5 });
}

#[test]
fn nonpositive_tile_sizes_match_one_pixel_tiles() {
    let area = Rect::new(0, 0, 4, 3);
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let source = pattern(depth, area);
        for params in all_filters().into_iter().chain([FilterParams::ShapeBlur { radius: 3.0, shape: BlurShape::Star }]) {
            let expected = apply_tiled(&source, &params, area, area, None, 1, Some(area));
            for tile in [0, -64, i32::MIN] {
                let actual = apply_tiled(&source, &params, area, area, None, tile, Some(area));
                assert_eq!(actual.read_region(area), expected.read_region(area), "{}: {depth:?}, tile={tile}", params.label());
                let cancellable = apply_tiled_with(&source, &params, area, area, None, tile, Some(area), &photocraft_raster::Interrupt::NONE)
                    .expect("a nonpositive tile size is normalized, not rejected");
                assert_eq!(cancellable.read_region(area), expected.read_region(area), "{}: {depth:?}, tile={tile}", params.label());
                let cancelled = photocraft_raster::Interrupt::cancel_only(&|| true);
                assert!(apply_tiled_with(&source, &params, area, area, None, tile, Some(area), &cancelled).is_none());
            }
        }
        assert_eq!(source.read_region(area), pattern(depth, area).read_region(area));
    }
}

#[test]
fn every_filter_is_tile_independent() {
    let s = pattern(SampleType::U8, R);
    for p in all_filters() {
        let area = output_area(&p, s.content_bounds(), R, None);
        let a = apply_tiled(&s, &p, area, R, None, 256, None);
        let b = apply_tiled(&s, &p, area, R, None, 7, None);
        let big = area.union(&R);
        assert!(a.to_interleaved(big) == b.to_interleaved(big), "{} differs between tile sizes", p.label());
    }
}

#[test]
fn every_filter_changes_something_and_respects_zero_selection() {
    let s = pattern(SampleType::U16, R);
    let none = Surface::new(PixelFormat::GRAY8);
    for p in all_filters() {
        let out = run(&s, &p);
        assert!(out != s, "{} did nothing", p.label());
        let area = output_area(&p, s.content_bounds(), R, None);
        let masked = apply(&s, &p, area, R, Some(&none));
        assert_eq!(masked.read_region(area), s.read_region(area), "{} ignored an empty selection", p.label());
    }
}

#[test]
fn half_selection_mixes_halfway() {
    let s = flat(SampleType::F32, R, [0.2, 0.4, 0.6, 1.0]);
    let sel = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[0.5]);
    let out = apply(&s, &FilterParams::Invert, R, R, Some(&sel));
    let p = out.pixel(5, 5);
    assert!((p[0] - 0.5).abs() < 1e-5 && (p[2] - 0.5).abs() < 1e-5, "{p:?}");
}

#[test]
fn gaussian_identity_at_tiny_radius() {
    let s = pattern(SampleType::U8, R);
    let out = run(&s, &FilterParams::GaussianBlur { radius: 0.01 });
    assert_eq!(out.to_interleaved(R), s.to_interleaved(R));
}

#[test]
fn blur_preserves_flat_colour_and_mass() {
    let s = flat(SampleType::F32, R, [0.3, 0.6, 0.9, 1.0]);
    let out = run(&s, &FilterParams::GaussianBlur { radius: 3.0 });
    let p = out.pixel(20, 15);
    assert!((p[0] - 0.3).abs() < 1e-5 && (p[3] - 1.0).abs() < 1e-5);
    // Transparency mass (sum of alpha) is preserved when blurring into the margin.
    let small = flat(SampleType::F32, Rect::new(10, 10, 20, 20), [1.0, 0.0, 0.0, 1.0]);
    for p in [FilterParams::GaussianBlur { radius: 2.0 }, FilterParams::BoxBlur { radius: 3.0 }] {
        let out = run(&small, &p);
        let big = Rect::new(-10, -10, 40, 40);
        let sum: f32 = out.read_region(big).as_chunks::<4>().0.iter().map(|px| px[3]).sum();
        assert!((sum - 100.0).abs() < 0.01, "{}: {sum}", p.label());
        // No colour bleeding from transparent pixels.
        let edge = out.pixel(9, 15);
        assert!(edge[3] > 0.0 && (edge[0] - 1.0).abs() < 1e-4, "{edge:?}");
    }
}

#[test]
fn blur_keeps_16bit_precision() {
    // A shallow 16-bit ramp (1/65535 per pixel) must stay a ramp after blurring.
    let mut s = Surface::new(fmt(SampleType::U16));
    let r = Rect::new(0, 0, 200, 1);
    let v: Vec<f32> = (0..200).flat_map(|x| [x as f32 / 65535.0, 0.0, 0.0, 1.0]).collect();
    s.write_region(r, &v);
    let out = apply(&s, &FilterParams::GaussianBlur { radius: 2.0 }, r, r, None);
    for x in 20..180 {
        let got = (out.pixel(x, 0)[0] * 65535.0).round() as i32;
        assert_eq!(got, x, "x={x}");
    }
}

#[test]
fn float_surfaces_keep_hdr_values() {
    let s = flat(SampleType::F32, R, [4.0, 2.0, 0.5, 1.0]);
    let out = run(&s, &FilterParams::GaussianBlur { radius: 2.0 });
    assert!((out.pixel(20, 15)[0] - 4.0).abs() < 1e-4);
}

#[test]
fn gaussian_sigma_matches_radius() {
    // A single bright pixel blurs into a Gaussian with sigma = radius.
    let mut s = Surface::new(fmt(SampleType::F32));
    s.write_pixel(20, 15, &[1.0, 1.0, 1.0, 1.0]);
    let out = apply(&s, &FilterParams::GaussianBlur { radius: 2.0 }, R, R, None);
    let a0 = out.pixel(20, 15)[3];
    let a2 = out.pixel(22, 15)[3];
    // exp(-d²/2σ²) at d = σ = 2 → e^-0.5
    assert!((a2 / a0 - (-0.5f32).exp()).abs() < 1e-3, "{}", a2 / a0);
}

#[test]
fn unsharp_threshold_and_contrast() {
    let s = pattern(SampleType::F32, R);
    let none = run(&s, &FilterParams::UnsharpMask { amount: 200.0, radius: 2.0, threshold: 255.0 });
    assert_eq!(none.read_region(R), s.read_region(R), "threshold 255 disables sharpening");
    let sharp = run(&s, &FilterParams::UnsharpMask { amount: 200.0, radius: 2.0, threshold: 0.0 });
    let var = |surf: &Surface| {
        let v = surf.read_region(Rect::new(5, 5, 35, 25));
        let reds: Vec<f32> = v.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        let m = reds.iter().sum::<f32>() / reds.len() as f32;
        reds.iter().map(|r| (r - m).powi(2)).sum::<f32>()
    };
    assert!(var(&sharp) > var(&s));
}

#[test]
fn high_pass_of_flat_is_mid_gray() {
    let s = flat(SampleType::F32, R, [0.9, 0.1, 0.4, 1.0]);
    let p = run(&s, &FilterParams::HighPass { radius: 4.0 }).pixel(20, 15);
    assert!((p[0] - 0.5).abs() < 1e-5 && (p[1] - 0.5).abs() < 1e-5);
}

/// Both noise distributions preserve alpha and share a seeded value across color channels.
#[test]
fn wide_high_pass_stays_close_to_the_gaussian_residual_at_an_edge() {
    let area = Rect::new(-128, 0, 128, 1);
    let mut src = flat(SampleType::F32, area, [0.25, 0.25, 0.25, 1.0]);
    src.fill_rect(Rect::new(0, 0, 128, 1), &[0.75, 0.75, 0.75, 1.0]);
    let radius = 64.0;
    let high = apply_in(&src, &FilterParams::HighPass { radius }, area, area, None, area);
    // A vertical step repeated at the layer edges reduces exact Gaussian convolution to one axis.
    let k = blur::gaussian_kernel(radius);
    for x in area.x0..area.x1 {
        let blurred: f32 = k.iter().enumerate().map(|(i, w)| w * if x + i as i32 >= (k.len() / 2) as i32 { 0.75 } else { 0.25 }).sum();
        assert!((high.pixel(x, 0)[0] - (0.5 + src.pixel(x, 0)[0] - blurred)).abs() < 0.01, "x={x}");
    }
}

#[test]
fn high_pass_box_widths_match_gaussian_blur_threshold() {
    for radius in [0.1, 1.0, 3.0, 4.0, f32::NAN] {
        assert!(blur::box_widths(&FilterParams::HighPass { radius }).is_none(), "radius {radius} should use direct kernel");
    }
    for radius in [4.1, 4.5, 10.0, 12.0, 30.0, 64.0, 1000.0, 25_000.0, f32::INFINITY] {
        let params = FilterParams::HighPass { radius };
        let got = blur::box_widths(&params);
        let want = blur::box_widths(&FilterParams::GaussianBlur { radius });
        assert!(got.is_some(), "radius {radius} should use box passes");
        assert_eq!(got, want, "radius {radius} should match GaussianBlur box widths");
        assert!(working_bytes(&params, R, R, 4) > 0, "radius {radius} should compute working bytes without overflowing");
    }
}

#[test]
fn high_pass_box_path_matches_exact_gaussian_and_has_no_tile_seams() {
    let area = Rect::new(0, 0, 160, 160);
    let mut src = Surface::new(PixelFormat::RGBA32F);
    let mut data = Vec::with_capacity(area.width() as usize * area.height() as usize * 4);
    let mut state = 0x1234_5678u32;
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (state >> 8) as f32 / ((1u32 << 24) as f32);
            let r = if x < 80 { 0.2 } else { 0.8 };
            let g = x as f32 / 159.0;
            let b = 0.25 + 0.5 * noise;
            let a = if y < 20 && x < 20 {
                0.0
            } else if y < 40 {
                0.5
            } else {
                1.0
            };
            data.extend_from_slice(&[r, g, b, a]);
        }
    }
    src.write_region(area, &data);

    for radius in [4.5, 10.0, 12.0, 30.0] {
        let high = apply_in(&src, &FilterParams::HighPass { radius }, area, area, None, area);
        let k = blur::gaussian_kernel(radius);
        let reach = (k.len() / 2) as i32;
        let img = crate::image::Image::read_clamped(&src, area.inflate(reach), area);
        let mut exact = blur::conv_sep(&img, area, &k, &k, true);
        let orig = src.read_region(area);
        sharpen::high_pass_residual(&mut exact, &orig, 4, true, None);
        let got = high.read_region(area);

        let mut max_diff = 0.0f32;
        for ((g, e), o) in got.as_chunks::<4>().0.iter().zip(exact.as_chunks::<4>().0).zip(orig.as_chunks::<4>().0) {
            assert_eq!(g[3], o[3], "radius {radius}: alpha must be preserved");
            if o[3] == 0.0 {
                assert_eq!(g, o, "radius {radius}: transparent pixels must be untouched");
                continue;
            }
            for c in 0..3 {
                max_diff = max_diff.max((g[c] - e[c]).abs());
            }
        }
        assert!(max_diff < 0.01, "radius {radius}: max_diff {max_diff} exceeded 0.01");

        // Seam check. The box path ignores the tile size and splits the work at fixed multiples of
        // the strip width, so the same picture moved by a few pixels meets those boundaries at
        // different columns and rows. A seam tied to the strips would then appear at other places
        // in the picture, and the moved result would differ from the original one.
        let (dx, dy) = (37, 11);
        let moved_area = Rect::new(area.x0 + dx, area.y0 + dy, area.x1 + dx, area.y1 + dy);
        let mut moved_src = Surface::new(PixelFormat::RGBA32F);
        moved_src.write_region(moved_area, &orig);
        let moved = apply_in(&moved_src, &FilterParams::HighPass { radius }, moved_area, moved_area, None, moved_area);
        assert!(got == moved.read_region(moved_area), "radius {radius} should not depend on where the strip boundaries fall");
    }
}

#[test]
fn wide_high_pass_discards_the_last_band_on_cancel() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let src = flat(SampleType::F32, R, [0.9, 0.1, 0.4, 1.0]);
    let cancelled = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    // This small image fits in one band. Cancel when its writeback reports progress.
    let progress = |fraction| {
        if fraction > 0.0 && fraction < 1.0 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    let ctl = photocraft_raster::Interrupt::new(&cancel, &progress);
    assert!(apply_tiled_with(&src, &FilterParams::HighPass { radius: 64.0 }, R, R, None, 64, Some(R), &ctl).is_none());
}

#[test]
fn maximum_high_pass_radius_preserves_alpha_and_mixes_the_residual() {
    let area = Rect::new(7, 9, 10, 10);
    let params = FilterParams::HighPass { radius: 1000.0 };
    // Even this three-pixel layer used to request over a GiB before running the filter.
    assert!(working_bytes(&params, area, area, 4) < 256 << 20);
    let mut src = Surface::new(PixelFormat::RGBA32F);
    src.write_region(area, &[0.2, 0.4, 0.6, 0.5, 0.8, 0.6, 0.4, 1.0, 0.9, 0.8, 0.7, 0.0]);
    let half = Surface::with_default(PixelFormat::new(photocraft_color::ColorMode::Grayscale, SampleType::F32, false), &[0.5]);
    let low = apply_in(&src, &FilterParams::GaussianBlur { radius: 1000.0 }, area, area, None, area);
    let high = apply_in(&src, &params, area, area, Some(&half), area);
    for x in area.x0..area.x1 {
        let (o, b, h) = (src.pixel(x, 9), low.pixel(x, 9), high.pixel(x, 9));
        assert_eq!(h[3], o[3]);
        if o[3] == 0.0 {
            assert_eq!(h, o);
            continue;
        }
        for c in 0..3 {
            assert!((h[c] - (o[c] + 0.5 + o[c] - b[c]) * 0.5).abs() < 1e-5);
        }
    }
}

#[test]
fn noise_is_deterministic_monochrome_and_centred() {
    for distribution in [Distribution::Uniform, Distribution::Gaussian] {
        let s = flat(SampleType::F32, R, [0.5, 0.5, 0.5, 1.0]);
        let p = FilterParams::AddNoise { amount: 50.0, distribution, monochromatic: true, seed: 1 };
        let a = run(&s, &p);
        assert_eq!(a, run(&s, &p));
        let v = a.read_region(R);
        let mut mean = 0.0;
        for px in v.as_chunks::<4>().0 {
            assert_eq!(px[0], px[1]);
            assert_eq!(px[1], px[2]);
            if matches!(distribution, Distribution::Uniform) {
                assert!((px[0] - 0.5).abs() <= 0.5 + 1e-6);
            }
            assert_eq!(px[3], 1.0);
            mean += px[0];
        }
        mean /= (v.len() / 4) as f32;
        assert!((mean - 0.5).abs() < 0.03, "{mean}");
        let other_seed = run(&s, &FilterParams::AddNoise { amount: 50.0, distribution, monochromatic: true, seed: 2 });
        assert_ne!(a, other_seed);
    }
}

/// RGB8 goldens at #27279's strength, with the extra level for Uniform only (#27282).
#[test]
fn monochrome_noise_matches_original_rgb8_bytes() {
    let area = Rect::new(0, 0, 3, 2);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    source.fill_rect(area, &[0.5, 0.5, 0.5]);
    let rgb_bytes = |surface: &Surface| surface.read_region(area).iter().map(|v| (v * 255.0).round() as u8).collect::<Vec<_>>();
    let cases: [(Distribution, [u8; 18]); 2] = [
        (Distribution::Uniform, [2, 2, 2, 65, 65, 65, 140, 140, 140, 5, 5, 5, 44, 44, 44, 108, 108, 108]),
        (Distribution::Gaussian, [34, 34, 34, 33, 33, 33, 86, 86, 86, 30, 30, 30, 255, 255, 255, 161, 161, 161]),
    ];
    for (distribution, expected) in cases {
        let monochrome = apply(&source, &FilterParams::AddNoise { amount: 50.0, distribution, monochromatic: true, seed: 1 }, area, area, None);
        assert_eq!(rgb_bytes(&monochrome).as_slice(), expected.as_slice(), "{distribution:?}");
        let colored = apply(&source, &FilterParams::AddNoise { amount: 50.0, distribution, monochromatic: false, seed: 1 }, area, area, None);
        assert!(rgb_bytes(&colored).as_chunks::<3>().0.iter().any(|pixel| pixel[0] != pixel[1] || pixel[1] != pixel[2]), "{distribution:?}");
    }
}

#[test]
fn median_and_dust_remove_a_speck() {
    let mut s = flat(SampleType::F32, R, [0.2, 0.2, 0.2, 1.0]);
    s.write_pixel(10, 10, &[1.0, 1.0, 1.0, 1.0]);
    let m = run(&s, &FilterParams::Median { radius: 1.0 });
    assert!((m.pixel(10, 10)[0] - 0.2).abs() < 1e-6);
    let keep = run(&s, &FilterParams::DustAndScratches { radius: 1.0, threshold: 255.0 });
    assert!((keep.pixel(10, 10)[0] - 1.0).abs() < 1e-6);
    let remove = run(&s, &FilterParams::DustAndScratches { radius: 1.0, threshold: 50.0 });
    assert!((remove.pixel(10, 10)[0] - 0.2).abs() < 1e-6);
}

#[test]
fn minimum_maximum_spread() {
    let mut s = flat(SampleType::F32, R, [0.5, 0.5, 0.5, 1.0]);
    s.write_pixel(10, 10, &[1.0, 1.0, 1.0, 1.0]);
    let mx = run(&s, &FilterParams::Maximum { radius: 1.0, preserve: Preserve::Squareness });
    assert!((mx.pixel(11, 11)[0] - 1.0).abs() < 1e-6);
    assert!((mx.pixel(12, 10)[0] - 0.5).abs() < 1e-6);
    let mn = run(&s, &FilterParams::Minimum { radius: 1.0, preserve: Preserve::Squareness });
    assert!((mn.pixel(10, 10)[0] - 0.5).abs() < 1e-6);
}

/// CMYK samples are ink, so Maximum spreads paper white and Minimum spreads ink, as Photoshop
/// does: Maximum r 1 removes a 1-px C 100% line on white, Minimum widens it to 3 px. Alpha goes the
/// other way in every mode (Maximum shrinks opaque areas, Minimum grows them).
#[test]
fn minimum_maximum_treat_cmyk_as_ink() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Cmyk, depth, true));
        s.fill_rect(R, &[0.0, 0.0, 0.0, 0.0, 1.0]);
        s.fill_rect(Rect::new(20, 0, 21, 30), &[1.0, 0.0, 0.0, 0.0, 1.0]);
        s.write_pixel(5, 5, &[0.0, 0.0, 0.0, 0.0, 0.0]);
        for preserve in [Preserve::Squareness, Preserve::Roundness] {
            let mx = run(&s, &FilterParams::Maximum { radius: 1.0, preserve });
            for x in 17..24 {
                assert!(mx.pixel(x, 15)[0].abs() < 1e-6, "{depth:?} {preserve:?} Maximum C at x {x}: {:?}", mx.pixel(x, 15));
            }
            assert!(mx.pixel(6, 5)[4].abs() < 1e-6, "{depth:?} {preserve:?} Maximum shrinks alpha");
            let mn = run(&s, &FilterParams::Minimum { radius: 1.0, preserve });
            for x in 17..24 {
                let want = if (19..=21).contains(&x) { 1.0 } else { 0.0 };
                assert!((mn.pixel(x, 15)[0] - want).abs() < 1e-6, "{depth:?} {preserve:?} Minimum C at x {x}: {:?}", mn.pixel(x, 15));
            }
            assert!((mn.pixel(5, 5)[4] - 1.0).abs() < 1e-6, "{depth:?} {preserve:?} Minimum grows alpha");
        }
    }
}

#[test]
fn maximum_roundness_grows_a_point_into_a_disc() {
    // One white pixel on black: Maximum spreads it over the structuring element itself.
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut s = flat(depth, R, [0.0, 0.0, 0.0, 1.0]);
        s.write_pixel(20, 15, &[1.0, 1.0, 1.0, 1.0]);
        for radius in [1.0f32, 2.0, 3.5, 6.0] {
            let round = run(&s, &FilterParams::Maximum { radius, preserve: Preserve::Roundness });
            let square = run(&s, &FilterParams::Maximum { radius, preserve: Preserve::Squareness });
            let (rs, ri) = (radius.round() as i32, radius.floor() as i32);
            for y in R.y0..R.y1 {
                for x in R.x0..R.x1 {
                    let (dx, dy) = (x - 20, y - 15);
                    let in_disc = dx * dx + dy * dy <= ri * ri + ri;
                    assert_eq!(round.pixel(x, y)[0] > 0.5, in_disc, "{depth:?} r {radius} at {dx},{dy}");
                    assert_eq!(square.pixel(x, y)[0] > 0.5, dx.abs() <= rs && dy.abs() <= rs, "{depth:?} r {radius} at {dx},{dy}");
                }
            }
        }
    }
}

/// The reference application's Roundness disc has radius `r + 0.5` (#15156): Minimum on one black
/// pixel, measured half-width per row `dy = 0, 1, …`, nothing beyond row `r`.
#[test]
fn minimum_roundness_disc_rows_match_reference() {
    let mut s = flat(SampleType::U8, R, [1.0, 1.0, 1.0, 1.0]);
    s.write_pixel(20, 15, &[0.0, 0.0, 0.0, 1.0]);
    for (radius, rows) in [(1.0f32, &[1, 1][..]), (2.0, &[2, 2, 1]), (3.0, &[3, 3, 2, 1]), (5.0, &[5, 5, 5, 4, 3, 2]), (5.9, &[5, 5, 5, 4, 3, 2])] {
        let got = run(&s, &FilterParams::Minimum { radius, preserve: Preserve::Roundness });
        let half_width = |dy: i32| (0..20).take_while(|dx| got.pixel(20 + dx, 15 + dy)[0] < 0.5).last();
        for dy in 0..=rows.len() as i32 {
            let want = rows.get(dy as usize).copied();
            assert_eq!(half_width(dy), want, "r {radius} row {dy}");
            assert_eq!(half_width(-dy), want, "r {radius} row -{dy}");
        }
    }
}

#[test]
fn minimum_maximum_roundness_match_brute_force() {
    // Exhaustive disc search on a textured image, both operators, a few radii (incl. fractional).
    // In 32-bit Minimum uses the square for Roundness too (#30890), so check Minimum on 16-bit
    // and Maximum on 32-bit.
    for (max, depth) in [(false, SampleType::U16), (true, SampleType::F32)] {
        let s = pattern(depth, R);
        let img = s.read_region(R);
        let at = |x: i32, y: i32, c: usize| -> Option<f32> { R.contains(x, y).then(|| img[((y * 40 + x) * 4) as usize + c]) };
        for radius in [1.0f32, 1.5, 2.9, 4.0] {
            let ri = radius.floor() as i32;
            let p = if max {
                FilterParams::Maximum { radius, preserve: Preserve::Roundness }
            } else {
                FilterParams::Minimum { radius, preserve: Preserve::Roundness }
            };
            let got = run(&s, &p);
            for y in R.y0 + ri..R.y1 - ri {
                for x in R.x0 + ri..R.x1 - ri {
                    for c in 0..3 {
                        let mut want = if max { f32::MIN } else { f32::MAX };
                        for dy in -ri..=ri {
                            for dx in -ri..=ri {
                                if dx * dx + dy * dy <= ri * ri + ri
                                    && let Some(v) = at(x + dx, y + dy, c)
                                {
                                    want = if max { want.max(v) } else { want.min(v) };
                                }
                            }
                        }
                        assert!((got.pixel(x, y)[c] - want).abs() < 1e-6, "{depth:?} r {radius} max {max} at {x},{y} c{c}");
                    }
                }
            }
        }
    }
}

#[test]
fn running_extreme_windows() {
    let v = [3.0, 1.0, 4.0, 1.0, 5.0, 9.0, 2.0, 6.0];
    let mut out = Vec::new();
    for k in 1..=v.len() {
        for max in [false, true] {
            crate::other::running_extreme(&v, k, max, &mut out);
            let want: Vec<f32> =
                v.windows(k).map(|w| w.iter().copied().fold(if max { f32::MIN } else { f32::MAX }, |a, b| if max { a.max(b) } else { a.min(b) })).collect();
            assert_eq!(out, want, "k {k} max {max}");
        }
    }
}

#[test]
fn minimum_maximum_old_params_default_to_squareness() {
    let p: FilterParams = serde_json::from_str(r#"{"filter":"minimum","radius":3}"#).unwrap();
    assert_eq!(p, FilterParams::Minimum { radius: 3.0, preserve: Preserve::Squareness });
    let p: FilterParams = serde_json::from_str(r#"{"filter":"maximum","radius":2,"preserve":"roundness"}"#).unwrap();
    assert_eq!(p, FilterParams::Maximum { radius: 2.0, preserve: Preserve::Roundness });
}

#[test]
fn offset_wrap_repeat_transparent() {
    let s = pattern(SampleType::U8, R);
    let full = run(&s, &FilterParams::Offset { horizontal: 40, vertical: 30, undefined: UndefinedAreas::Wrap });
    assert_eq!(full.to_interleaved(R), s.to_interleaved(R));
    let t = run(&s, &FilterParams::Offset { horizontal: 5, vertical: 0, undefined: UndefinedAreas::Transparent });
    assert_eq!(t.pixel(2, 3)[3], 0.0);
    assert_eq!(t.pixel(15, 3), s.pixel(10, 3));
    let rp = run(&s, &FilterParams::Offset { horizontal: 5, vertical: 0, undefined: UndefinedAreas::Repeat });
    assert_eq!(rp.pixel(2, 3), s.pixel(0, 3));
}

#[test]
fn mosaic_cells_are_uniform() {
    let s = pattern(SampleType::F32, R);
    let m = run(&s, &FilterParams::Mosaic { cell_size: 5.0 });
    assert_eq!(m.pixel(0, 0), m.pixel(4, 4));
    assert_ne!(m.pixel(4, 4), m.pixel(5, 4));
}

#[test]
fn stylize_basics() {
    let s = flat(SampleType::F32, R, [0.8, 0.3, 0.1, 1.0]);
    let e = run(&s, &FilterParams::Emboss { angle: 45.0, height: 3.0, amount: 100.0 }).pixel(20, 15);
    assert!((e[0] - 0.5).abs() < 1e-5 && (e[1] - 0.5).abs() < 1e-5, "{e:?}");
    let f = run(&s, &FilterParams::FindEdges).pixel(20, 15);
    assert!((f[0] - 1.0).abs() < 1e-6);
    let so = run(&s, &FilterParams::Solarize).pixel(3, 3);
    assert!((so[0] - 0.2).abs() < 1e-6 && (so[1] - 0.3).abs() < 1e-6);
    let d = run(&s, &FilterParams::Desaturate).pixel(3, 3);
    assert!((d[0] - d[1]).abs() < 1e-6 && (d[1] - d[2]).abs() < 1e-6);
}

/// CMYK samples are ink (1 = full ink): Find Edges leaves flat areas white (no ink, not 100% ink)
/// and Solarize inverts the channels below 50% ink, as Photoshop does (#4222). Alpha is untouched.
#[test]
fn find_edges_and_solarize_treat_cmyk_as_ink() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let f = PixelFormat::new(ColorMode::Cmyk, depth, true);
        let mut s = Surface::new(f);
        s.fill_rect(R, &[0.1, 0.1, 0.1, 0.1, 1.0]);
        let e = run(&s, &FilterParams::FindEdges).pixel(20, 15);
        assert!(e[..4].iter().all(|v| v.abs() < 1e-6) && (e[4] - 1.0).abs() < 1e-6, "{depth:?} flat CMYK -> white: {e:?}");
        let mut s = Surface::new(f);
        s.fill_rect(R, &[0.1, 0.2, 0.8, 0.9, 0.6]);
        let so = run(&s, &FilterParams::Solarize).pixel(3, 3);
        let want = [0.9, 0.8, 0.8, 0.9, 0.6];
        assert!(so.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{depth:?} solarize CMYK: {so:?}");
    }
    // RGB keeps the light-polarity behaviour: flat -> white, channels above 50% invert.
    let s = flat(SampleType::U8, R, [0.1, 0.2, 0.8, 1.0]);
    let e = run(&s, &FilterParams::FindEdges).pixel(20, 15);
    assert!(e[..3].iter().all(|v| (v - 1.0).abs() < 1e-6), "{e:?}");
    let so = run(&s, &FilterParams::Solarize).pixel(3, 3);
    assert!(so.iter().zip([0.1, 0.2, 0.2, 1.0]).all(|(a, b)| (a - b).abs() < 0.01), "{so:?}");
}

#[test]
fn distortions_are_identity_at_zero() {
    let s = pattern(SampleType::U8, R);
    for p in [
        FilterParams::Twirl { angle: 0.0 },
        FilterParams::Pinch { amount: 0.0 },
        FilterParams::Spherize { amount: 0.0, mode: SpherizeMode::Normal },
        FilterParams::Ripple { amount: 0.0, size: RippleSize::Large },
    ] {
        let out = run(&s, &p);
        assert_eq!(out.to_interleaved(R), s.to_interleaved(R), "{}", p.label());
    }
}

#[test]
fn twirl_keeps_centre_and_outside() {
    let s = pattern(SampleType::F32, Rect::new(0, 0, 40, 40));
    let b = Rect::new(0, 0, 40, 40);
    let out = apply(&s, &FilterParams::Twirl { angle: 180.0 }, b, b, None);
    assert_eq!(out.pixel(0, 0), s.pixel(0, 0), "corner is outside the twirl circle");
    assert_ne!(out.pixel(20, 12), s.pixel(20, 12));
}

/// #5643: on a wide image Twirl, Pinch and Spherize fill the ellipse inscribed in the bounds, as
/// Photoshop's do, not just a circle fitted to the height: a point near the left and right edges
/// on the middle row changes, the corners don't, and a square still uses its inscribed circle.
#[test]
fn round_distortions_fill_the_inscribed_ellipse() {
    let b = Rect::new(0, 0, 80, 40);
    let s = pattern(SampleType::F32, b);
    for p in [FilterParams::Twirl { angle: 180.0 }, FilterParams::Pinch { amount: 80.0 }, FilterParams::Spherize { amount: 80.0, mode: SpherizeMode::Normal }] {
        let out = apply(&s, &p, b, b, None);
        // 30 px left of centre on the middle row: outside the old 20 px circle, inside the ellipse.
        assert_ne!(out.pixel(10, 21), s.pixel(10, 21), "{p:?}");
        assert_ne!(out.pixel(69, 18), s.pixel(69, 18), "{p:?}");
        for (x, y) in [(0, 0), (79, 0), (0, 39), (79, 39)] {
            assert_eq!(out.pixel(x, y), s.pixel(x, y), "{p:?}: corner ({x}, {y}) is outside the ellipse");
        }
    }
}

#[test]
fn motion_blur_spreads_along_angle_only() {
    let mut s = flat(SampleType::F32, R, [0.0, 0.0, 0.0, 1.0]);
    for y in 0..30 {
        s.write_pixel(20, y, &[1.0, 1.0, 1.0, 1.0]);
    }
    let h = run(&s, &FilterParams::MotionBlur { angle: 0.0, distance: 6.0 });
    assert!(h.pixel(22, 15)[0] > 0.05);
    let v = run(&s, &FilterParams::MotionBlur { angle: 90.0, distance: 6.0 });
    assert!(v.pixel(22, 15)[0] < 1e-4);
}

#[test]
fn params_serde_roundtrip() {
    for p in all_filters() {
        let j = serde_json::to_string(&p).unwrap();
        let back: FilterParams = serde_json::from_str(&j).unwrap();
        assert_eq!(back, p, "{j}");
    }
    let p: FilterParams = serde_json::from_str(r#"{"filter":"unsharpMask","amount":50,"radius":1,"threshold":0}"#).unwrap();
    assert_eq!(p, FilterParams::UnsharpMask { amount: 50.0, radius: 1.0, threshold: 0.0 });
}

#[test]
fn halos_and_output_area() {
    assert_eq!(FilterParams::GaussianBlur { radius: 2.0 }.halo(), Halo::Radius(7));
    assert_eq!(FilterParams::Twirl { angle: 1.0 }.halo(), Halo::Bounds);
    let content = Rect::new(10, 10, 20, 20);
    assert_eq!(output_area(&FilterParams::Invert, content, R, None), content.inflate(0));
    assert_eq!(output_area(&FilterParams::Twirl { angle: 1.0 }, content, R, None), R);
    assert_eq!(output_area(&FilterParams::BoxBlur { radius: 1.0 }, content, R, Some(Rect::new(0, 0, 12, 12))), Rect::new(8, 8, 12, 12));
    assert!(output_area(&FilterParams::Invert, Rect::EMPTY, R, None).is_empty());
    // Fibers renders without reading the layer: an empty layer still fills the bounds (#5241).
    let fibers = FilterParams::Fibers { variance: 16.0, strength: 4.0, seed: 0, foreground: [0.0; 4], background: [1.0; 4] };
    assert_eq!(output_area(&fibers, Rect::EMPTY, R, None), R);
    assert_eq!(output_area(&fibers, content, R, Some(Rect::new(0, 0, 12, 12))), Rect::new(0, 0, 12, 12));
}

#[test]
fn other_colour_modes_work() {
    for mode in [ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        let f = PixelFormat::new(mode, SampleType::U8, true);
        let mut s = Surface::new(f);
        let px: Vec<f32> = vec![0.4; f.channels() - 1].into_iter().chain([1.0]).collect();
        s.fill_rect(R, &px);
        for p in [
            FilterParams::GaussianBlur { radius: 1.0 },
            FilterParams::Desaturate,
            FilterParams::Emboss { angle: 0.0, height: 1.0, amount: 100.0 },
            FilterParams::Twirl { angle: 50.0 },
        ] {
            let out = run(&s, &p);
            assert_eq!(out.format(), f);
        }
    }
}

#[test]
fn layer_filters_repeat_the_canvas_edge() {
    // A fully opaque layer covering the canvas stays opaque at the edge (no transparent fade-in)
    // and doesn't grow past the canvas; without an extent, samples beyond the data are transparent.
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let canvas = Rect::new(0, 0, 40, 30);
        let s = flat(depth, canvas, [0.2, 0.6, 0.4, 1.0]);
        let p = FilterParams::GaussianBlur { radius: 6.0 };
        let area = output_area(&p, s.content_bounds(), canvas, None);
        let clamped = apply_in(&s, &p, area, canvas, None, canvas);
        assert_eq!(clamped.content_bounds(), canvas, "{depth:?}: grew past the canvas");
        for (x, y) in [(0, 0), (39, 0), (0, 29), (39, 29), (20, 0)] {
            let px = clamped.pixel(x, y);
            assert!((px[3] - 1.0).abs() < 1e-3, "{depth:?}: alpha faded at ({x},{y}): {}", px[3]);
            assert!((px[1] - 0.6).abs() < 2e-3, "{depth:?}: colour changed at ({x},{y})");
        }
        let faded = apply(&s, &p, area, canvas, None);
        assert!(faded.pixel(0, 0)[3] < 0.9, "{depth:?}: unclamped path should read transparency");
    }
}

/// Photoshop 27.11's Polar Coordinates turn counter-clockwise from 12 o'clock: just left of the
/// top centre, Rectangular to Polar samples the source's left edge (clockwise would take its right).
#[test]
fn polar_coordinates_turn_counter_clockwise() {
    let r = Rect::new(0, 0, 64, 64);
    let mut s = flat(SampleType::U8, r, [0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 32, 64), &[1.0, 0.0, 0.0, 1.0]);
    let p = FilterParams::PolarCoordinates { mode: PolarMode::RectangularToPolar };
    let out = apply(&s, &p, r, r, None);
    let left_of_top = out.rgba(28, 12);
    assert!(left_of_top[0] > 0.9 && left_of_top[2] < 0.1, "{left_of_top:?}");
    // The corners outside the circle repeat the source's edge instead of going transparent.
    assert!(out.rgba(0, 0)[3] > 0.99, "{:?}", out.rgba(0, 0));
}

/// `mix_selection` before #4533, one selection lookup per pixel: the oracle for the per-tile read.
fn mix_selection_reference(data: &mut [f32], t: Rect, sel: &Surface, orig: &crate::image::Image, alpha: bool) {
    let w = t.width() as usize;
    for (i, px) in data.chunks_exact_mut(orig.ch.max(1)).enumerate() {
        let (x, y) = (t.x0 + (i % w) as i32, t.y0 + (i / w) as i32);
        let k = sel.pixel(x, y)[0].clamp(0.0, 1.0);
        if k >= 1.0 {
            continue;
        }
        if k <= 0.0 {
            for (c, v) in px.iter_mut().enumerate() {
                *v = orig.get(x, y, c);
            }
            continue;
        }
        if alpha {
            let a = px.len() - 1;
            let original_alpha = orig.get(x, y, a);
            let filtered_alpha = px[a];
            if original_alpha != filtered_alpha {
                let mixed_alpha = original_alpha + (filtered_alpha - original_alpha) * k;
                let original_weight = original_alpha * (1.0 - k);
                let filtered_weight = filtered_alpha * k;
                for (c, v) in px[..a].iter_mut().enumerate() {
                    *v = if mixed_alpha > 0.0 { (orig.get(x, y, c) * original_weight + *v * filtered_weight) / mixed_alpha } else { 0.0 };
                }
                px[a] = mixed_alpha;
                continue;
            }
        }
        for (c, v) in px.iter_mut().enumerate() {
            let o = orig.get(x, y, c);
            *v = o + (*v - o) * k;
        }
    }
}

/// Reading the selection once per tile gives exactly the per-pixel result (#4533): a soft
/// selection with fully selected, unselected and partial pixels, with and without alpha, on a
/// tile that crosses the selection's tile boundaries.
#[test]
fn mix_selection_reads_the_selection_once_per_tile() {
    let noise = |seed: u32, n: usize| -> Vec<f32> {
        (0..n as u32)
            .map(|i| {
                let mut h = seed.wrapping_mul(0x9e37_79b9) ^ i.wrapping_mul(0x85eb_ca6b);
                h ^= h >> 13;
                h = h.wrapping_mul(0xc2b2_ae35);
                (h >> 16) as f32 / 65535.0
            })
            .collect()
    };
    let t = Rect::new(200, 180, 330, 300);
    let n = (t.width() * t.height()) as usize;
    let mut sel = Surface::new(PixelFormat::GRAY8);
    sel.fill_rect(Rect::new(150, 150, 260, 250), &[1.0]);
    let soft = Rect::new(260, 150, 330, 250);
    sel.write_region(soft, &noise(5, (soft.width() * soft.height()) as usize));
    for (alpha, fmt) in [(true, PixelFormat::RGBA8), (false, PixelFormat { alpha: false, ..PixelFormat::RGBA8 })] {
        let ch = fmt.channels();
        let orig = crate::image::Image { rect: t, ch, data: noise(1, n * ch) };
        let filtered = noise(2, n * ch);
        let (mut a, mut b) = (filtered.clone(), filtered);
        mix_selection(&mut a, t, &sel, &orig, alpha);
        mix_selection_reference(&mut b, t, &sel, &orig, alpha);
        assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()), "alpha {alpha}: results differ");
    }
}

#[test]
fn blur_halos_follow_the_clamped_radius_and_never_overflow() {
    let smart = |radius| FilterParams::SmartBlur { radius, threshold: 25.0, quality: BlurQuality::default(), mode: SmartBlurMode::default() };
    assert_eq!(smart(1e9).halo(), Halo::Radius(101));
    assert_eq!(smart(f32::INFINITY).halo(), Halo::Radius(101));
    let gaussian = FilterParams::GaussianBlur { radius: f32::INFINITY };
    assert_eq!(gaussian.halo(), Halo::Radius(i32::MAX));
}

/// Radial Blur reads past the frame as its edge pixels, as Photoshop does (#10542): a Spin arc
/// leaves the canvas near the corners, and an opaque layer stays opaque there instead of fading.
/// Photoshop 2025, Spin 10 on an opaque 200 × 200 layer: every pixel keeps full alpha.
#[test]
fn radial_spin_keeps_an_opaque_layer_opaque_at_the_corners() {
    let b = Rect::new(0, 0, 64, 64);
    let mut src = crate::image::Image::new(b, 4);
    for px in src.data.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[0.8, 0.5, 0.2, 1.0]);
    }
    let ctx = Ctx { bounds: b, mode: photocraft_color::ColorMode::Rgb, alpha: true };
    for method in [RadialMethod::Spin, RadialMethod::Zoom] {
        let params = FilterParams::RadialBlur { amount: 10.0, method, quality: RadialQuality::Good, center_x: 0.5, center_y: 0.5 };
        let out = kernel(&params, &src, b, &ctx);
        for (i, px) in out.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 64, i / 64);
            assert!((px[3] - 1.0).abs() < 1e-5, "{method:?} at ({x}, {y}): alpha {}", px[3]);
            assert!((px[0] - 0.8).abs() < 1e-5, "{method:?} at ({x}, {y}): red {}", px[0]);
        }
    }
}

/// Displace reads the output area grown by its map's reach (#10444). Without a selection the
/// engine frames the canvas and the layer's pixels past it, so that source reaches past the canvas
/// into the frame, and filter admission prices it (tanish2k09 review on #10462): at least the
/// source [`distort2::displace_source`] allocates, past the canvas too, beyond what a filter that
/// reads only the canvas is charged.
#[test]
fn displace_admission_counts_a_frame_past_the_canvas() {
    let params = FilterParams::Displace { horizontal: 10.0, vertical: 10.0, stretch: true, undefined: UndefinedAreas::Repeat, map: None, map_8bit: true };
    let canvas = Rect::new(0, 0, 128, 128);
    let frame = Rect::new(0, 0, 256, 256);
    let mut layer = Surface::new(PixelFormat::RGBA8);
    layer.fill_rect(frame, &[0.5, 0.25, 0.75, 1.0]);
    let source = distort2::displace_source(&layer, canvas, frame, (10.0, 10.0), UndefinedAreas::Repeat);
    assert!(source.rect.intersect(&frame).size().area() > canvas.size().area(), "the source reaches past the canvas into the frame");
    let floats = 4 * 4u64;
    let canvas_only = FilterParams::Shear { points: vec![[0.0, 0.0], [1.0, 0.0]], undefined: UndefinedAreas::Repeat };
    let extra = working_bytes(&params, canvas, frame, 4) - working_bytes(&canvas_only, canvas, canvas, 4);
    assert!(extra >= (source.rect.size().area() - canvas.size().area()) * floats, "the source's pixels past the canvas, as floats: {extra}");
}

/// CodeRabbit on #10462: a layer pixel a million pixels past the canvas on both axes makes
/// Displace's frame about 10¹² pixels, but Displace reads only the canvas grown by its map's
/// reach, so admission charges the same as for a frame of the canvas alone, a few MB, not 16 TB.
#[test]
fn displace_admission_prices_its_source_not_a_frame_to_a_far_pixel() {
    let params = FilterParams::Displace { horizontal: 10.0, vertical: 10.0, stretch: true, undefined: UndefinedAreas::Wrap, map: None, map_8bit: true };
    let canvas = Rect::new(0, 0, 128, 128);
    let mut layer = Surface::new(PixelFormat::RGBA8);
    layer.fill_rect(canvas, &[0.5, 0.25, 0.75, 1.0]);
    layer.write_pixel(1_000_000, 1_000_000, &[1.0, 0.0, 0.0, 1.0]);
    let frame = canvas.union(&layer.content_bounds());
    let bytes = working_bytes(&params, canvas, frame, 4);
    assert_eq!(bytes, working_bytes(&params, canvas, canvas, 4), "the frame's size is not charged");
    assert!(bytes < 64 << 20, "{bytes} bytes");
    let source = distort2::displace_source(&layer, canvas, frame, (10.0, 10.0), UndefinedAreas::Wrap);
    assert!(bytes >= source.data.len() as u64 * 4, "at least the source it reads");
}

/// A Filter Gallery worker holds its working copy over the whole window its stack reaches, and a
/// stack with a Cutout also works over the whole image before the tiles and over each worker's
/// window after it.
#[test]
fn gallery_admission_counts_the_working_copies() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("thread pool");
    let canvas = Rect::new(0, 0, 4096, 4096);
    let glow = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    let cutout = GalleryEffect::new(GalleryFilter::Cutout);
    let stack = |effects: &[&GalleryEffect]| FilterParams::FilterGallery { effects: effects.iter().map(|e| (*e).clone()).collect() };
    let bytes = |p: &FilterParams| pool.install(|| working_bytes(p, canvas, canvas, 4));

    let alone = stack(&[&glow]);
    let Halo::Radius(reach) = alone.halo_for(canvas) else { panic!("Diffuse Glow has a radius halo") };
    let tile = auto_tile(&alone, canvas) as u64;
    let window = (tile + 2 * reach as u64).pow(2);
    // The whole estimate, as for the other radius filters above: the result buffers (alone more
    // than the workers' windows, so a lower bound would not notice a missing working copy), then
    // per worker the source window and three tile buffers (4 samples of f32 per pixel) and the
    // working copy (12 samples of f32 per pixel of the window).
    let workers = 4.min(canvas.size().area().div_ceil(tile * tile));
    let results = (canvas.size().area() * 16).min(RESULT_BUDGET as u64) * 3;
    let worker = (window + 3 * tile * tile) * 16 + window * 12 * 4;
    assert_eq!(bytes(&alone), results + worker * workers);

    let lone = bytes(&stack(&[&cutout]));
    assert!(bytes(&stack(&[&glow, &cutout])) >= lone + canvas.size().area() * 12 * 4);
    assert!(bytes(&stack(&[&cutout, &glow])) >= lone + window * 12 * 4 * 4);
}
