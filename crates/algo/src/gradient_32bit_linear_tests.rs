//! #17541: a 32-bit document holds a gradient ramp in linear light. The Smooth black → white ramp
//! is the reference application's measured one, and a ramp converted for 32 bits lands in linear
//! light where the same stops land encoded in 8 bits.

use photocraft_color::PixelFormat;
use photocraft_color::blend::BlendMode;
use photocraft_color::convert::srgb_to_linear;
use photocraft_raster::Surface;

use super::{FillMode, GradientShape, Rect, in_linear_light, paint_gradient, smooth_black_to_white_in_linear_light};

/// The reference application's values at every tenth, 32-bit, dither off.
const SMOOTH: [f32; 11] = [0.0, 0.0, 0.006, 0.023, 0.062, 0.125, 0.221, 0.363, 0.554, 0.781, 1.0];

const TENTHS: [i32; 11] = [100, 160, 220, 280, 340, 400, 460, 520, 580, 640, 700];

/// An 800 × 600 gradient from (100, 300) to (700, 300), dither off.
fn painted(format: PixelFormat, stops: &[(f32, [f32; 4])]) -> Surface {
    let mut s = Surface::new(format);
    paint_gradient(
        &mut s,
        Rect::new(0, 0, 800, 600),
        (100.0, 300.0),
        (700.0, 300.0),
        GradientShape::Linear,
        stops,
        false,
        1.0,
        FillMode::Blend(BlendMode::Normal),
        false,
        None,
        false,
    );
    s
}

#[test]
fn the_smooth_black_to_white_ramp_is_the_reference_s_in_linear_light() {
    let s = painted(PixelFormat::RGBA32F, &smooth_black_to_white_in_linear_light());
    for (x, want) in TENTHS.iter().zip(SMOOTH) {
        let got = s.rgba(*x, 300)[0];
        assert!((got - want).abs() <= 0.005, "x {x}: {got}, expected {want} within 0.005");
    }
}

#[test]
fn converted_stops_reach_a_32_bit_surface_in_linear_light_and_the_ramp_between_is_straight() {
    // A colour with every channel different at each end, so each channel is read on its own.
    let stops = [(0.0, [0.25, 0.5, 0.75, 1.0]), (1.0, [0.9, 0.1, 0.6, 1.0])];
    let linear = in_linear_light(&stops);
    let s = painted(PixelFormat::RGBA32F, &linear);
    let encoded = painted(PixelFormat::RGBA8, &stops);
    for c in 0..3 {
        // Each end holds the linear light of the level the 8-bit ramp holds there. A level near
        // white is 0.009 of linear light.
        for x in [100, 700] {
            let (value, code) = (s.rgba(x, 300)[c], encoded.rgba(x, 300)[c]);
            assert!((value - srgb_to_linear(code)).abs() <= 0.012, "x {x}, channel {c}: {value} in 32 bits, code {code} in 8 bits");
        }
        // Equally spaced points of the ramp are equally far apart: it is straight in linear light.
        // In the encoded codes it is not, which is why a colour ramp that was not measured keeps
        // its stops as they are.
        let [a, b, d] = [160, 400, 640].map(|x| s.rgba(x, 300)[c]);
        assert!((b - a - (d - b)).abs() <= 1e-4, "channel {c}: {a}, {b}, {d}");
    }
    assert_eq!(s.rgba(400, 300)[3], 1.0, "the alpha is not converted");
}
