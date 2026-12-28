//! [`blend_into_float_quick_mask`]: Subtract keeps results below zero in a 32-bit Quick Mask (#28221). Partly covered
//! pixels, which were not measured, and every other target still stop at zero.

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{Blend, Source, blend_into, blend_into_float_quick_mask};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 8, y1: 8 };
const SOURCE: f32 = 0.75;

/// A colour of `SOURCE` subtracted from a one-channel surface of `value`, at `opacity` through a selection of `coverage`.
fn subtracted(sample: SampleType, value: f32, opacity: f32, coverage: Option<f32>, quick_mask: bool) -> f32 {
    subtracted_color([SOURCE, SOURCE, SOURCE, 1.0], sample, value, opacity, coverage, quick_mask)
}

/// [`subtracted`] with the colour `color`.
fn subtracted_color(color: [f32; 4], sample: SampleType, value: f32, opacity: f32, coverage: Option<f32>, quick_mask: bool) -> f32 {
    let gray = |v: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, false));
        s.fill_rect(AREA, &[v]);
        s
    };
    let mut surf = gray(value);
    let sel = coverage.map(gray);
    let b = Blend { mode: BlendMode::Subtract, opacity, keep_alpha: false, restore: false, threshold: false, mask_target: true, opacity_steps: false };
    let fill = if quick_mask { blend_into_float_quick_mask } else { blend_into };
    fill(&mut surf, AREA, &Source::Color(color), sel.as_ref(), b).unwrap();
    surf.sample_channel(4, 4, 0)
}

#[test]
fn full_coverage_keeps_the_plain_difference() {
    for coverage in [None, Some(1.0)] {
        for value in [1.0, 0.5, 0.0, -0.5] {
            let got = subtracted(SampleType::F32, value, 1.0, coverage, true);
            assert!((got - (value - SOURCE)).abs() < 1e-5, "{value} at coverage {coverage:?}: {got}");
        }
    }
}

#[test]
fn partial_opacity_or_coverage_blends_as_before() {
    for (opacity, coverage) in [(0.5, None), (1.0, Some(0.5))] {
        let got = subtracted(SampleType::F32, 0.5, opacity, coverage, true);
        assert_eq!(got, subtracted(SampleType::F32, 0.5, opacity, coverage, false), "opacity {opacity}, coverage {coverage:?}");
        assert!((got - 0.25).abs() < 1e-5, "half way from 0.5 to a difference stopped at 0: {got}");
    }
}

#[test]
fn a_source_alpha_above_one_does_not_make_up_for_partial_opacity() {
    let color = [SOURCE, SOURCE, SOURCE, 2.0];
    let [got, before] = [true, false].map(|quick_mask| subtracted_color(color, SampleType::F32, 0.5, 0.5, None, quick_mask));
    assert_eq!(got, before);
}

#[test]
fn a_float_difference_stays_finite() {
    let got = subtracted_color([f32::MAX, f32::MAX, f32::MAX, 1.0], SampleType::F32, -f32::MAX, 1.0, None, true);
    assert!(got.is_finite() && got < 0.0, "{got}");
}
