//! #27279: Add Noise's Amount is a share of the document's full range, as in the reference
//! application: Uniform spreads evenly from minus to plus Amount, and Gaussian's standard
//! deviation is Amount.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 160, y1: 160 };

/// Add Noise over a flat gray `value` (0 to 1), as the red channel's samples.
fn red(depth: SampleType, value: f32, amount: f32, distribution: Distribution, monochromatic: bool) -> Vec<f32> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    s.fill_rect(AREA, &[value, value, value, 1.0]);
    let out = apply(&s, &FilterParams::AddNoise { amount, distribution, monochromatic, seed: 11 }, AREA, AREA, None);
    out.read_region(AREA).as_chunks::<4>().0.iter().map(|p| p[0]).collect()
}

/// The lowest and highest value and the standard deviation, in steps of a range of `full`.
fn spread(v: &[f32], full: f64) -> (f64, f64, f64) {
    let v: Vec<f64> = v.iter().map(|&x| f64::from(x) * full).collect();
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
    (v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max), sd)
}

fn near(got: f64, want: f64, by: f64) -> bool {
    (got - want).abs() <= by
}

#[test]
fn uniform_noise_in_8_bit_spreads_by_the_amount_to_both_sides() {
    for (amount, low, high, sd) in [(12.5, 96.0, 161.0, 18.8), (25.0, 64.0, 193.0, 37.0), (50.0, 0.0, 255.0, 74.3)] {
        let got = spread(&red(SampleType::U8, 128.0 / 255.0, amount, Distribution::Uniform, false), 255.0);
        assert!(near(got.0, low, 2.0) && near(got.1, high, 2.0) && near(got.2, sd, 1.0), "{amount} %: {got:?}");
    }
}

#[test]
fn gaussian_noise_in_8_bit_has_the_amount_as_its_standard_deviation() {
    // At 25 % the ends of the range cut the noise, so it is a little under 63.75.
    for (amount, sd) in [(12.5, 31.8), (25.0, 61.9)] {
        let got = spread(&red(SampleType::U8, 128.0 / 255.0, amount, Distribution::Gaussian, false), 255.0);
        assert!(near(got.2, sd, 1.0), "{amount} %: {got:?}");
    }
}

#[test]
fn noise_in_16_bit_scales_with_the_16_bit_range() {
    let gray = 32896.0 / 65535.0;
    let uniform = spread(&red(SampleType::U16, gray, 25.0, Distribution::Uniform, false), 65535.0);
    assert!(near(uniform.0, 16528.0, 100.0) && near(uniform.1, 49249.0, 100.0), "{uniform:?}");
    let gaussian = spread(&red(SampleType::U16, gray, 1.0, Distribution::Gaussian, false), 65535.0);
    assert!(near(gaussian.2, 648.0, 20.0), "{gaussian:?}");
}

#[test]
fn uniform_noise_on_32_bit_black_reaches_the_amount_below_and_above_zero() {
    let got = spread(&red(SampleType::F32, 0.0, 25.0, Distribution::Uniform, false), 1.0);
    assert!(near(got.0, -0.25, 0.002) && near(got.1, 0.25, 0.002), "{got:?}");
}

#[test]
fn monochromatic_noise_is_as_strong_as_colour_noise() {
    for (distribution, sd) in [(Distribution::Uniform, 37.0), (Distribution::Gaussian, 61.9)] {
        for monochromatic in [false, true] {
            let got = spread(&red(SampleType::U8, 128.0 / 255.0, 25.0, distribution, monochromatic), 255.0);
            assert!(near(got.2, sd, 1.0), "{distribution:?} monochromatic {monochromatic}: {got:?}");
        }
    }
}
