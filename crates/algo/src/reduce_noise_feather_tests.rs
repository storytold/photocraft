//! #31786: along the soft edge of a selection Reduce Noise changes the brightness by the selection's strength and, in
//! RGB, the colour by the square of it.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 102, y1: 40 };

fn reduce_noise(colour: f32) -> FilterParams {
    FilterParams::ReduceNoise {
        strength: 10.0,
        preserve_details: 0.0,
        reduce_color_noise: colour,
        sharpen_details: 0.0,
        remove_jpeg_artifact: false,
        channels: Default::default(),
    }
}

/// A mid-grey layer with strong noise in every channel, and an alpha that differs from pixel to pixel.
fn noisy(mode: ColorMode, sample: SampleType) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(mode, sample, true));
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as f32 / 65535.0
    };
    for (x, y) in (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))) {
        let mut px: Vec<f32> = (0..surface.channels()).map(|_| 0.35 + 0.3 * next()).collect();
        *px.last_mut().unwrap() = if (x + y) % 7 == 0 { 0.0 } else { 1.0 - 0.5 * next() };
        surface.write_pixel(x, y, &px);
    }
    surface
}

/// A selection that fades from everything at the left to nothing at the right.
fn fading() -> Surface {
    let mut mask = Surface::new(PixelFormat::GRAY8);
    for x in AREA.x0..AREA.x1 {
        mask.fill_rect(Rect::new(x, AREA.y0, x + 1, AREA.y1), &[strength(x)]);
    }
    mask
}

fn strength(x: i32) -> f32 {
    ((1.0 - (x as f32 - 1.0) / 99.0).clamp(0.0, 1.0) * 255.0).round() / 255.0
}

/// The change of a pixel split into brightness and colour.
fn split(before: &[f32], after: &[f32]) -> (f32, [f32; 3]) {
    let change = [after[0] - before[0], after[1] - before[1], after[2] - before[2]];
    let brightness = 0.299 * change[0] + 0.587 * change[1] + 0.114 * change[2];
    (brightness, change.map(|c| c - brightness))
}

#[test]
fn brightness_follows_the_strength_and_colour_its_square() {
    // In 8 bits both results are rounded, which moves the colour part by up to 1.8 levels.
    for (sample, tolerance) in [(SampleType::U8, 1.8 / 255.0), (SampleType::U16, 1e-4)] {
        let source = noisy(ColorMode::Rgb, sample);
        for colour in [0.0, 100.0] {
            let full = apply(&source, &reduce_noise(colour), AREA, AREA, None);
            let faded = apply(&source, &reduce_noise(colour), AREA, AREA, Some(&fading()));
            let mut most = 0.0f32;
            for (x, y) in (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))) {
                let (before, all, some) = (source.pixel(x, y), full.pixel(x, y), faded.pixel(x, y));
                let (k, (brightness, tint), (some_brightness, some_tint)) = (strength(x), split(&before, &all), split(&before, &some));
                assert!((some_brightness - k * brightness).abs() < tolerance, "{sample:?}, ({x}, {y}): {some_brightness} of {brightness} at {k}");
                for (got, whole) in some_tint.into_iter().zip(tint) {
                    assert!((got - k * k * whole).abs() < tolerance, "{sample:?}, ({x}, {y}): {got} of {whole} at {k}");
                    most = most.max(whole.abs());
                }
                assert_eq!(some[3], before[3], "({x}, {y}): the alpha stays");
            }
            // Without colour cleaning there is no colour change to fade, so the result is the plain mix.
            assert_eq!(most > 0.05, colour > 0.0, "{sample:?}, colour {colour}: {most}");
        }
    }
}

#[test]
fn a_hard_selection_and_other_modes_and_filters_mix_as_before() {
    let mut hard = Surface::new(PixelFormat::GRAY8);
    hard.fill_rect(Rect::new(20, 0, 60, 30), &[1.0]);
    for (mode, params, mask) in [
        (ColorMode::Rgb, reduce_noise(100.0), &hard),
        (ColorMode::Grayscale, reduce_noise(100.0), &fading()),
        (ColorMode::Cmyk, reduce_noise(100.0), &fading()),
        (ColorMode::Lab, reduce_noise(100.0), &fading()),
        (ColorMode::Rgb, FilterParams::Solarize, &fading()),
    ] {
        let source = noisy(mode, SampleType::U16);
        let (full, some) = (apply(&source, &params, AREA, AREA, None), apply(&source, &params, AREA, AREA, Some(mask)));
        for (x, y) in (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))) {
            let k = mask.pixel(x, y)[0];
            for ((before, all), got) in source.pixel(x, y).iter().zip(full.pixel(x, y).iter()).zip(some.pixel(x, y).iter()) {
                assert!((got - (before + k * (all - before))).abs() < 1e-4, "{mode:?}, {}, ({x}, {y}): {got} from {before} and {all} at {k}", params.label());
            }
        }
    }
}
