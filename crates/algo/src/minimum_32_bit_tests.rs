//! #30890: in 32-bit documents Minimum uses the square for Roundness too (radius rounded half up,
//! at least 1), while 8-bit/16-bit Minimum and 32-bit Maximum keep their Roundness disc.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

use crate::{FilterParams, Preserve, apply_in, apply_tiled, try_apply_preview_in_with};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 21, y1: 21 };
const CENTER: (i32, i32) = (10, 10);

fn dot_surface(depth: SampleType, bg: [f32; 4], dot: [f32; 4]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    s.fill_rect(CANVAS, &bg);
    s.write_pixel(CENTER.0, CENTER.1, &dot);
    s
}

fn black_dot(depth: SampleType) -> Surface {
    dot_surface(depth, [1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0])
}

fn white_dot(depth: SampleType) -> Surface {
    dot_surface(depth, [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0])
}

fn assert_solid_square(surface: &Surface, half: i32, is_marked: impl Fn([f32; 4]) -> bool, label: &str) {
    for y in CANVAS.y0..CANVAS.y1 {
        for x in CANVAS.x0..CANVAS.x1 {
            let expected = (x - CENTER.0).abs() <= half && (y - CENTER.1).abs() <= half;
            assert_eq!(is_marked(surface.rgba(x, y)), expected, "{label} at ({x}, {y})");
        }
    }
}

#[test]
fn minimum_32_bit_roundness_matches_squareness_for_measured_radii() {
    let src = black_dot(SampleType::F32);
    let is_black = |px: [f32; 4]| px[0] < 0.5 && px[1] < 0.5 && px[2] < 0.5;

    let round_half = apply_in(&src, &FilterParams::Minimum { radius: 0.5, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
    let square_one = apply_in(&src, &FilterParams::Minimum { radius: 1.0, preserve: Preserve::Squareness }, CANVAS, CANVAS, None, CANVAS);
    assert_eq!(round_half.to_interleaved(CANVAS), square_one.to_interleaved(CANVAS));
    assert_solid_square(&round_half, 1, is_black, "32-bit Roundness 0.5");

    let round_one = apply_in(&src, &FilterParams::Minimum { radius: 1.0, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
    assert_eq!(round_one.to_interleaved(CANVAS), square_one.to_interleaved(CANVAS));
    assert_solid_square(&round_one, 1, is_black, "32-bit Roundness 1.0");

    let round_two = apply_in(&src, &FilterParams::Minimum { radius: 2.0, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
    let square_two = apply_in(&src, &FilterParams::Minimum { radius: 2.0, preserve: Preserve::Squareness }, CANVAS, CANVAS, None, CANVAS);
    assert_eq!(round_two.to_interleaved(CANVAS), square_two.to_interleaved(CANVAS));
    assert_solid_square(&round_two, 2, is_black, "32-bit Roundness 2.0 (corners included)");
}

#[test]
fn minimum_32_bit_roundness_rounds_half_up_at_least_one_and_is_tile_independent() {
    let src = black_dot(SampleType::F32);
    let is_black = |px: [f32; 4]| px[0] < 0.5;

    for (radius, expected_half) in [(0.2f32, 1), (0.4, 1), (0.5, 1), (1.4, 1), (1.5, 2), (2.4, 2), (2.5, 3)] {
        let round_params = FilterParams::Minimum { radius, preserve: Preserve::Roundness };
        let square_params = FilterParams::Minimum { radius: expected_half as f32, preserve: Preserve::Squareness };

        let whole = apply_in(&src, &round_params, CANVAS, CANVAS, None, CANVAS);
        let square = apply_in(&src, &square_params, CANVAS, CANVAS, None, CANVAS);
        assert_eq!(whole.to_interleaved(CANVAS), square.to_interleaved(CANVAS), "radius {radius}");
        assert_solid_square(&whole, expected_half, is_black, &format!("32-bit Roundness {radius}"));

        let tiled = apply_tiled(&src, &round_params, CANVAS, CANVAS, None, 5, Some(CANVAS));
        assert_eq!(tiled.to_interleaved(CANVAS), whole.to_interleaved(CANVAS), "tiled mismatch at radius {radius}");
    }
}

#[test]
fn minimum_32_bit_preview_matches_apply() {
    let src = black_dot(SampleType::F32);
    let is_black = |px: [f32; 4]| px[0] < 0.5;
    for (radius, expected_half) in [(0.5f32, 1), (1.0, 1), (2.0, 2)] {
        let params = FilterParams::Minimum { radius, preserve: Preserve::Roundness };
        let applied = apply_in(&src, &params, CANVAS, CANVAS, None, CANVAS);
        let preview = try_apply_preview_in_with(&src, &params, CANVAS, CANVAS, None, CANVAS, &Interrupt::NONE).expect("preview succeeds");
        assert_eq!(preview.to_interleaved(CANVAS), applied.to_interleaved(CANVAS), "preview mismatch at radius {radius}");
        assert_solid_square(&preview, expected_half, is_black, &format!("32-bit preview Roundness {radius}"));
    }
}

#[test]
fn minimum_8_bit_and_16_bit_roundness_keep_the_disc() {
    for depth in [SampleType::U8, SampleType::U16] {
        let src = black_dot(depth);

        // Radius 0.5 floors to 0 in 8-bit/16-bit Roundness, leaving only the center pixel black.
        let half = apply_in(&src, &FilterParams::Minimum { radius: 0.5, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
        assert_eq!(half.to_interleaved(CANVAS), src.to_interleaved(CANVAS), "{depth:?} Roundness 0.5");

        // Radius 2 uses the disc: the four corners of the 5x5 square stay white.
        let two = apply_in(&src, &FilterParams::Minimum { radius: 2.0, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
        for (dx, dy) in [(-2, -2), (2, -2), (-2, 2), (2, 2)] {
            assert!(two.rgba(CENTER.0 + dx, CENTER.1 + dy)[0] > 0.5, "{depth:?} Roundness 2 corner ({dx},{dy}) should stay white");
        }
        assert!(two.rgba(CENTER.0 + 2, CENTER.1)[0] < 0.5, "{depth:?} Roundness 2 axis should be black");
    }
}

#[test]
fn maximum_32_bit_roundness_keeps_the_disc() {
    let src = white_dot(SampleType::F32);

    // Radius 0.5 floors to 0 for Maximum Roundness even in 32-bit.
    let half = apply_in(&src, &FilterParams::Maximum { radius: 0.5, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
    assert_eq!(half.to_interleaved(CANVAS), src.to_interleaved(CANVAS), "32-bit Maximum Roundness 0.5");

    // Radius 2 keeps the disc: corners of the 5x5 square stay black.
    let two = apply_in(&src, &FilterParams::Maximum { radius: 2.0, preserve: Preserve::Roundness }, CANVAS, CANVAS, None, CANVAS);
    for (dx, dy) in [(-2, -2), (2, -2), (-2, 2), (2, 2)] {
        assert!(two.rgba(CENTER.0 + dx, CENTER.1 + dy)[0] < 0.5, "32-bit Maximum Roundness 2 corner ({dx},{dy}) should stay black");
    }
    assert!(two.rgba(CENTER.0 + 2, CENTER.1)[0] > 0.5, "32-bit Maximum Roundness 2 axis should be white");
}
