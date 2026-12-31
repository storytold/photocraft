//! Reduce Color Noise at the measured middle settings and across the slider (#30179).
use crate::{Distribution, FilterParams, apply};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

/// Standard deviation of channel minus brightness in the grey patch, in 8-bit levels.
fn colour_noise(image: &Surface) -> f64 {
    let patch = image.read_region(Rect::new(64, 12, 160, 108));
    let (mut sum, mut squares) = (0.0, 0.0);
    for &[r, g, b] in patch.as_chunks::<3>().0 {
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        for v in [r, g, b] {
            let d = f64::from(v - y);
            sum += d;
            squares += d * d;
        }
    }
    let n = patch.len() as f64;
    255.0 * (squares / n - (sum / n).powi(2)).sqrt()
}

/// The colour noise Reduce Color Noise at `colour` leaves on the same noisy grey, with the other settings at 0.
fn grey_colour_noise(sample: SampleType, colour: f32) -> f64 {
    let area = Rect::new(0, 0, 224, 120);
    let mut image = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, false));
    image.fill_rect(area, &[0.5; 3]);
    let noise = FilterParams::AddNoise { amount: 10.0, distribution: Distribution::Gaussian, monochromatic: false, seed: 33 };
    let before = apply(&image, &noise, area, area, None);
    let settings =
        FilterParams::ReduceNoise { strength: 0.0, preserve_details: 0.0, reduce_color_noise: colour, sharpen_details: 0.0, remove_jpeg_artifact: false };
    colour_noise(&apply(&before, &settings, area, area, None))
}

#[test]
fn a_higher_setting_never_leaves_more_colour_noise() {
    // 8-bit RGB squares the unfiltered share, 16-bit keeps the slider fraction.
    for sample in [SampleType::U8, SampleType::U16] {
        let left = [0.0, 1.0, 10.0, 25.0, 45.0, 50.0, 60.0, 75.0, 90.0, 99.0, 100.0].map(|colour| (colour, grey_colour_noise(sample, colour)));
        for pair in left.windows(2) {
            assert!(pair[1].1 <= pair[0].1, "{sample:?}: {left:?}");
        }
    }
}

#[test]
fn only_eight_bit_rgb_blends_in_the_squared_share() {
    // Measured only in 8-bit RGB (#30179): 16-bit RGB keeps the slider fraction, so it leaves more.
    let (eight, sixteen) = (grey_colour_noise(SampleType::U8, 50.0), grey_colour_noise(SampleType::U16, 50.0));
    assert!(sixteen > eight + 2.0, "8-bit {eight}, 16-bit {sixteen}");
}

#[test]
fn middle_settings_clean_the_grey_patch_and_full_strength_keeps_the_coloured_patches() {
    let area = Rect::new(0, 0, 224, 120);
    let mut image = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    image.fill_rect(area, &[0.5; 3]);
    image.fill_rect(Rect::new(0, 0, 48, 120), &[0.78, 0.24, 0.24]);
    image.fill_rect(Rect::new(176, 0, 224, 120), &[0.24, 0.78, 0.24]);
    let noise = FilterParams::AddNoise { amount: 10.0, distribution: Distribution::Gaussian, monochromatic: false, seed: 33 };
    let before = apply(&image, &noise, area, area, None);
    let run = |strength, preserve_details, reduce_color_noise, sharpen_details| {
        let settings = FilterParams::ReduceNoise { strength, preserve_details, reduce_color_noise, sharpen_details, remove_jpeg_artifact: false };
        apply(&before, &settings, area, area, None)
    };
    assert_eq!(before.read_region(area), run(0.0, 0.0, 0.0, 0.0).read_region(area));
    let full = run(0.0, 0.0, 100.0, 0.0);
    let start = colour_noise(&before);
    let half = colour_noise(&run(0.0, 0.0, 50.0, 0.0));
    let defaults = colour_noise(&run(6.0, 60.0, 45.0, 25.0));
    let end = colour_noise(&full);
    assert!((start - 22.9).abs() < 1.0, "input {start}");
    assert!((half - 8.6).abs() < 1.5 && (defaults - 10.5).abs() < 1.5 && end < 5.5, "half {half}, defaults {defaults}, full {end}");
    for (x, dominant) in [(12, 0), (188, 1)] {
        let patch = full.read_region(Rect::new(x, 12, x + 24, 108));
        for c in 0..3 {
            let mean = patch.as_chunks::<3>().0.iter().map(|p| p[c]).sum::<f32>() * 3.0 / patch.len() as f32;
            assert!((mean - if c == dominant { 0.78 } else { 0.24 }).abs() < 0.05, "channel {c} at {x}: {mean}");
        }
    }
}
