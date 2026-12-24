//! #27350: Color Halftone in a Lab document screens L, a and b themselves, at the angles of
//! Channel 1, 2 and 3, as the reference application does, instead of an RGB conversion.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 120, y1: 80 };
const ANGLES: [f32; 4] = [108.0, 162.0, 90.0, 45.0];
/// a and b of a neutral colour, stored.
const NEUTRAL: f32 = 128.0 / 255.0;

fn surface(mode: ColorMode, depth: SampleType, pixel: impl Fn(i32, i32) -> Vec<f32>) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, depth, true));
    let data: Vec<f32> = (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))).flat_map(|(x, y)| pixel(x, y)).collect();
    s.write_region(AREA, &data);
    s
}

fn halftone(s: &Surface, angles: [f32; 4]) -> Surface {
    apply(s, &FilterParams::ColorHalftone { max_radius: 8.0, angles }, AREA, AREA, None)
}

fn channel(s: &Surface, c: usize) -> Vec<f32> {
    s.read_region(AREA).chunks_exact(s.channels()).map(|p| p[c]).collect()
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

/// A different ramp in each channel, and an alpha ramp.
fn ramps(x: i32, y: i32) -> Vec<f32> {
    let (u, v) = (x as f32 / 119.0, y as f32 / 79.0);
    vec![0.2 + 0.6 * u, 0.3 + 0.5 * v, 0.8 - 0.4 * u, 0.25 + 0.75 * v]
}

#[test]
fn lab_channels_get_the_dots_the_same_values_get_in_rgb() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let lab = halftone(&surface(ColorMode::Lab, depth, ramps), ANGLES);
        let rgb = halftone(&surface(ColorMode::Rgb, depth, ramps), ANGLES);
        for c in 0..3 {
            assert!(channel(&lab, c) == channel(&rgb, c), "{depth:?} channel {c}");
        }
    }
}

#[test]
fn each_angle_turns_only_its_own_lab_channel() {
    let s = surface(ColorMode::Lab, SampleType::U8, ramps);
    let before = halftone(&s, ANGLES);
    for turned in 0..4 {
        let mut angles = ANGLES;
        angles[turned] += 20.0;
        let after = halftone(&s, angles);
        let changed = [0, 1, 2].map(|c| channel(&before, c) != channel(&after, c));
        assert_eq!(changed, [0, 1, 2].map(|c| c == turned), "Channel {}", turned + 1);
    }
}

#[test]
fn a_neutral_grey_gets_a_and_b_dots_over_half_of_the_area() {
    let out = halftone(&surface(ColorMode::Lab, SampleType::U8, |_, _| vec![0.6, NEUTRAL, NEUTRAL, 1.0]), ANGLES);
    for c in [1, 2] {
        let v = channel(&out, c);
        assert!(v.contains(&0.0) && v.contains(&1.0), "channel {c} goes from end to end");
        assert!((mean(&v) - 0.5).abs() < 0.05, "channel {c}: {}", mean(&v));
    }
}

#[test]
fn black_and_white_keep_their_lightness_and_get_a_and_b_dots() {
    for lightness in [0.0, 1.0] {
        let out = halftone(&surface(ColorMode::Lab, SampleType::U8, |_, _| vec![lightness, NEUTRAL, NEUTRAL, 1.0]), ANGLES);
        // The corner where four full dots meet stays a little open, as in an RGB channel.
        let l = channel(&out, 0);
        assert!((mean(&l) - lightness).abs() < 0.005, "L {lightness}: {}", mean(&l));
        for c in [1, 2] {
            let v = channel(&out, c);
            assert!(v.contains(&0.0) && v.contains(&1.0), "L {lightness}, channel {c}");
        }
    }
}

#[test]
fn alpha_stays_as_it_was_in_lab() {
    let s = surface(ColorMode::Lab, SampleType::U8, ramps);
    assert_eq!(channel(&halftone(&s, ANGLES), 3), channel(&s, 3));
}

#[test]
fn cmyk_dots_still_follow_the_ink() {
    let out = halftone(&surface(ColorMode::Cmyk, SampleType::U8, |_, _| vec![0.0, 0.25, 0.75, 1.0, 1.0]), ANGLES);
    for (c, ink) in [0.0, 0.25, 0.75, 1.0].into_iter().enumerate() {
        assert!((mean(&channel(&out, c)) - ink).abs() < 0.06, "ink {c}: {}", mean(&channel(&out, c)));
    }
}
