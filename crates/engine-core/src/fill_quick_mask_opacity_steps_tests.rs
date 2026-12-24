//! `Blend::opacity_steps` (a fill into the Quick Mask of a 16- or 32-bit RGB document, #28218): fully selected pixels
//! take the opacity rounded to 1/255, partly selected ones, which were not measured, take the exact fraction.

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{Blend, Source, blend_into};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 8, y1: 8 };

/// Black at `opacity` over a white one-channel surface, on the 0..255 scale.
fn black_over_white(sample: SampleType, opacity: f32, coverage: Option<f32>, opacity_steps: bool) -> f32 {
    let mut surf = Surface::new(PixelFormat::new(ColorMode::Grayscale, sample, false));
    surf.fill_rect(AREA, &[1.0]);
    let sel = coverage.map(|c| {
        let mut sel = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        sel.fill_rect(AREA, &[c]);
        sel
    });
    let b = Blend { mode: BlendMode::Normal, opacity, keep_alpha: false, restore: false, threshold: false, mask_target: true, opacity_steps };
    blend_into(&mut surf, AREA, &Source::Color([0.0, 0.0, 0.0, 1.0]), sel.as_ref(), b).unwrap();
    surf.sample_channel(4, 4, 0) * 255.0
}

#[test]
fn a_fully_selected_pixel_takes_whole_opacity_steps() {
    for sample in [SampleType::U16, SampleType::F32] {
        // Each opacity and the whole level the nearest 1/255 step leaves of white.
        for (opacity, want) in [(0.5, 127.0), (0.25, 191.0), (0.33, 171.0), (0.999, 0.0), (0.001, 255.0)] {
            for coverage in [None, Some(1.0)] {
                let got = black_over_white(sample, opacity, coverage, true);
                assert!((got - want).abs() < 0.01, "{sample:?} at {opacity}, coverage {coverage:?}: {got}, not {want}");
            }
        }
    }
}

#[test]
fn a_partly_selected_pixel_and_other_targets_keep_the_exact_opacity() {
    for sample in [SampleType::U16, SampleType::F32] {
        let partly = black_over_white(sample, 0.5, Some(0.5), true);
        assert!((partly - 191.25).abs() < 0.01, "{sample:?}, half selected: {partly}");
        let other = black_over_white(sample, 0.5, None, false);
        assert!((other - 127.5).abs() < 0.01, "{sample:?}, without steps: {other}");
    }
}
