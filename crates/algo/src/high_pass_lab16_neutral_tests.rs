//! #30324: High Pass on a 16-bit Lab layer keeps flat areas neutral. The filter adds the middle
//! of each channel to the residual; for a and b of a Lab pixel that middle is 128/255, not 0.5.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 160, y1: 8 };
/// a and b of a neutral colour, stored.
const NEUTRAL: f32 = 128.0 / 255.0;
/// One 16-bit step, with room for the float arithmetic.
const STEP16: f32 = 2.0 / 65535.0;

fn lab(depth: SampleType, fill: impl Fn(i32) -> [f32; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Lab, depth, false));
    let data: Vec<f32> = (AREA.y0..AREA.y1).flat_map(|_| (AREA.x0..AREA.x1).flat_map(&fill)).collect();
    s.write_region(AREA, &data);
    s
}

fn high_pass(s: &Surface, radius: f32) -> Surface {
    apply_in(s, &FilterParams::HighPass { radius }, AREA, AREA, None, AREA)
}

fn blur(s: &Surface, radius: f32) -> Surface {
    apply_in(s, &FilterParams::GaussianBlur { radius }, AREA, AREA, None, AREA)
}

/// The same pixel of a flat black layer: L 0, a 0, b 0.
const BLACK: [f32; 3] = [0.0, NEUTRAL, NEUTRAL];

#[test]
fn flat_black_lab16_stays_neutral_at_every_radius() {
    let s = lab(SampleType::U16, |_| BLACK);
    // 3 and 10 take the exact kernel; 64 and above take the box-blur path.
    for radius in [0.5, 3.0, 10.0, 63.0, 64.0, 200.0, 1000.0] {
        let p = high_pass(&s, radius).pixel(80, 4);
        assert!((p[0] - 0.5).abs() < STEP16, "radius {radius}: L {}", p[0]);
        assert!((p[1] - NEUTRAL).abs() < STEP16, "radius {radius}: a {}", p[1]);
        assert!((p[2] - NEUTRAL).abs() < STEP16, "radius {radius}: b {}", p[2]);
    }
}

#[test]
fn flat_gray_lab16_stays_neutral() {
    let s = lab(SampleType::U16, |_| [0.6, NEUTRAL, NEUTRAL]);
    for radius in [3.0, 64.0] {
        let p = high_pass(&s, radius).pixel(80, 4);
        assert!((p[1] - NEUTRAL).abs() < STEP16 && (p[2] - NEUTRAL).abs() < STEP16, "radius {radius}: {p:?}");
    }
}

/// a and b are still filtered: the residual of a step in a and b, around the neutral middle.
#[test]
fn coloured_lab16_still_filters_a_and_b() {
    let s = lab(SampleType::U16, |x| if x < 80 { [0.5, NEUTRAL, NEUTRAL] } else { [0.5, 166.0 / 255.0, 175.0 / 255.0] });
    for radius in [3.0, 64.0] {
        let (high, low) = (high_pass(&s, radius), blur(&s, radius));
        let tolerance = if radius >= 64.0 { 0.01 } else { 3.0 * STEP16 };
        for x in [60, 78, 79, 80, 81, 100] {
            let (o, h, b) = (s.pixel(x, 4), high.pixel(x, 4), low.pixel(x, 4));
            for c in 1..3 {
                assert!((h[c] - (NEUTRAL + o[c] - b[c])).abs() < tolerance, "radius {radius} x {x} channel {c}: {} vs {}", h[c], NEUTRAL + o[c] - b[c]);
            }
        }
        // The step is visible, not flattened away.
        assert!((high.pixel(80, 4)[1] - NEUTRAL).abs() > 0.02, "radius {radius}");
    }
}

/// 8-bit Lab is rounded to the same bytes as before: the residual is added to 0.5.
#[test]
fn lab8_keeps_its_result() {
    let s = lab(SampleType::U8, |x| if x < 80 { [0.5, NEUTRAL, NEUTRAL] } else { [0.5, 166.0 / 255.0, 175.0 / 255.0] });
    for radius in [3.0, 64.0] {
        let (high, low) = (high_pass(&s, radius), blur(&s, radius));
        let flat = high_pass(&lab(SampleType::U8, |_| BLACK), radius).pixel(80, 4);
        assert_eq!([flat[1], flat[2]], [NEUTRAL, NEUTRAL], "radius {radius}");
        if radius < 64.0 {
            for x in [78, 79, 80, 81, 82] {
                let (o, b, h) = (s.pixel(x, 4), low.pixel(x, 4), high.pixel(x, 4));
                for c in 0..3 {
                    // `b` is a stored byte already; the old formula's value, rounded to a byte.
                    let want = ((0.5 + o[c] - b[c]) * 255.0).round() / 255.0;
                    assert!((h[c] - want).abs() <= 1.0 / 255.0 + 1e-6, "x {x} channel {c}: {} vs {want}", h[c]);
                }
            }
        }
    }
}

/// 32-bit float Lab was not measured: it keeps adding 0.5.
#[test]
fn lab_float_keeps_its_result() {
    let s = lab(SampleType::F32, |_| BLACK);
    for radius in [3.0, 64.0] {
        let p = high_pass(&s, radius).pixel(80, 4);
        assert!((p[1] - 0.5).abs() < 1e-5 && (p[2] - 0.5).abs() < 1e-5, "radius {radius}: {p:?}");
    }
}

/// Transparent pixels of a layer are left alone, as before.
#[test]
fn lab16_with_alpha_keeps_transparent_pixels_and_alpha() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Lab, SampleType::U16, true));
    let opaque = Rect::new(0, 0, 80, 8);
    s.fill_rect(opaque, &[0.0, NEUTRAL, NEUTRAL, 1.0]);
    for radius in [3.0, 64.0] {
        let high = apply_in(&s, &FilterParams::HighPass { radius }, AREA, AREA, None, AREA);
        let p = high.pixel(20, 4);
        assert!((p[1] - NEUTRAL).abs() < STEP16 && (p[2] - NEUTRAL).abs() < STEP16 && p[3] == 1.0, "radius {radius}: {p:?}");
        assert_eq!(high.pixel(120, 4)[3], 0.0, "radius {radius}");
    }
}
