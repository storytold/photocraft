//! #18071: Perspective Crop's Bilinear reductions average fine source detail.

use super::*;

fn reduction() -> Homography {
    Homography([4.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 1.0])
}

#[test]
fn every_line_phase_averages_to_the_measured_112_level() {
    let src = Rect::new(0, 0, 16, 16);
    for line in 0..16 {
        for x in 0..4 {
            let plan = crop_bilinear_plan(&reduction(), x, 1, src).unwrap().unwrap();
            assert_eq!(plan.samples, 16);
            let mut sample = [0.0; 4];
            sample_crop_bilinear(plan, &|sx, _, channel| if channel == 3 || sx == line { 1.0 } else { 64.0 / 255.0 }, &mut sample);
            let expected = if x == line / 4 { 111.75 } else { 64.0 };
            assert!((sample[0] * 255.0 - expected).abs() < 1e-9, "line {line}, column {x}: {:?}", sample);
            assert_eq!(sample[3], 1.0);
        }
    }
}

#[test]
fn stripes_remain_averaged_under_a_projective_skew() {
    let inv = Homography([4.0, 0.8, 0.0, 0.2, 4.0, 0.0, 0.002, 0.0, 1.0]);
    for y in 1..8 {
        for x in 1..8 {
            let plan = crop_bilinear_plan(&inv, x, y, Rect::new(0, 0, 64, 64)).unwrap().unwrap();
            let mut sample = [0.0; 4];
            sample_crop_bilinear(plan, &|sx, _, channel| if channel == 3 || sx % 2 == 0 { 1.0 } else { 64.0 / 255.0 }, &mut sample);
            assert!((0.5..0.8).contains(&sample[0]), "fine stripes must average at ({x}, {y}): {sample:?}");
            assert!((sample[3] - 1.0).abs() < 1e-12);
        }
    }
}

#[test]
fn thin_source_coverage_is_the_same_for_each_line_placement() {
    for line in 0..4 {
        let plan = crop_bilinear_plan(&reduction(), 0, 1, Rect::new(line, 0, line + 1, 16)).unwrap().unwrap();
        let mut sample = [0.0; 4];
        sample_crop_bilinear(plan, &|_, _, channel| if channel == 0 || channel == 3 { 1.0 } else { 0.0 }, &mut sample);
        assert_eq!(plan.coverage[0], Some(0.25));
        assert_eq!(plan.coverage[1], Some(1.0));
        assert_eq!(sample, [1.0, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn enlargement_and_half_size_keep_the_existing_two_by_two_sampler() {
    for scale in [0.5, 1.0, 2.0] {
        let inv = Homography([scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, 1.0]);
        assert!(crop_bilinear_plan(&inv, 4, 4, Rect::new(0, 0, 32, 32)).unwrap().is_none());
    }
}

#[test]
fn non_finite_projective_footprints_fail_before_sampling() {
    for value in [f64::NAN, f64::INFINITY, f64::MAX] {
        let inv = Homography([value, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 1.0]);
        assert!(crop_bilinear_plan(&inv, 0, 0, Rect::new(0, 0, 16, 16)).is_err());
    }
}

// Surface integration coverage follows. The small standalone check runs the sampling tests above.

use photocraft_color::{ColorMode, SampleType};

#[test]
fn axis_aligned_crop_matches_image_size_for_all_channel_models_and_depths() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let fmt = PixelFormat::new(mode, depth, true);
            let rect = Rect::new(0, 0, 16, 16);
            for line in 0..16 {
                let mut src = Surface::new(fmt);
                let mut gray = vec![64.0 / 255.0; fmt.channels()];
                *gray.last_mut().unwrap() = 1.0;
                src.fill_rect(rect, &gray);
                src.fill_rect(Rect::new(line, 0, line + 1, 16), &vec![1.0; fmt.channels()]);
                let expected = crate::resample::resize_surface_in_canvas(&src, 0.25, 0.25, Resample::Bilinear, rect);
                let h = Homography([0.25, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0]);
                let crop = warp_surface_clipped_for_crop(&src, rect, &h, Interp::Bilinear, Rect::new(0, 0, 4, 4)).unwrap();
                for x in 0..4 {
                    let value = crop.pixel(x, 1);
                    let reference = expected.pixel(x, 1);
                    for (value, expected) in value.iter().zip(reference) {
                        assert!((value - expected).abs() <= 1.0 / 255.0, "{mode:?}, {depth:?}, line {line}, x {x}: {value} vs {expected}");
                    }
                }
            }
        }
    }
}

#[test]
fn thin_opaque_lines_keep_premultiplied_colour_and_quarter_coverage() {
    for line in 0..4 {
        let mut src = Surface::new(PixelFormat::RGBA32F);
        src.fill_rect(Rect::new(line, 0, line + 1, 16), &[1.0, 0.0, 0.0, 1.0]);
        let h = Homography([0.25, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0]);
        let crop = warp_surface_clipped_for_crop(&src, src.content_bounds(), &h, Interp::Bilinear, Rect::new(0, 0, 4, 4)).unwrap();
        let pixel = crop.pixel(0, 1);
        assert_eq!(pixel, vec![1.0, 0.0, 0.0, 0.25], "line {line}");
    }
}

#[test]
fn other_interpolation_paths_and_bilinear_enlargement_match_exactly() {
    let mut src = Surface::new(PixelFormat::RGBA32F);
    let rect = Rect::new(0, 0, 16, 16);
    src.fill_rect(rect, &[0.25, 0.5, 0.75, 1.0]);
    src.fill_rect(Rect::new(3, 0, 4, 16), &[1.0, 0.0, 0.0, 0.5]);
    for (scale, interpolation) in [(0.25, Interp::Nearest), (0.25, Interp::Bicubic), (2.0, Interp::Bilinear)] {
        let h = Homography([scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, 1.0]);
        let clip = Rect::new(0, 0, (16.0 * scale) as i32, (16.0 * scale) as i32);
        let before = warp_surface_clipped(&src, rect, &h, interpolation, clip).unwrap();
        let crop = warp_surface_clipped_for_crop(&src, rect, &h, interpolation, clip).unwrap();
        assert_eq!(crop.read_region(clip), before.read_region(clip), "{interpolation:?}, scale {scale}");
    }
    let h = Homography([0.25, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 1.0]);
    let direct = warp_surface_clipped(&src, rect, &h, Interp::Bilinear, Rect::new(0, 0, 4, 4)).unwrap();
    assert_eq!(direct.pixel(0, 1), vec![0.25, 0.5, 0.75, 1.0], "Free Transform keeps direct Bilinear sampling");
}

#[test]
fn an_absurd_sparse_reduction_is_refused_without_a_dense_source_read() {
    let mut src = Surface::new(PixelFormat::RGBA32F);
    src.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
    let h = Homography([0.0001, 0.0, 0.0, 0.0, 0.0001, 0.0, 0.0, 0.0, 1.0]);
    let result = warp_surface_clipped_for_crop(&src, Rect::new(0, 0, 10_000, 10_000), &h, Interp::Bilinear, Rect::new(0, 0, 1, 1));
    assert!(matches!(result, Err(photocraft_raster::AllocationError::SizeOverflow)));
}
