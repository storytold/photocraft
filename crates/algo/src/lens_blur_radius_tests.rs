//! #30681: Lens Blur's Radius is about the width of the blur, not half of it.

use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

pub(super) fn lens(radius: f32) -> FilterParams {
    FilterParams::LensBlur {
        radius,
        blades: 6,
        curvature: 0.0,
        rotation: 0.0,
        depth: DepthSource::None,
        focal_distance: 0.0,
        invert_depth: false,
        brightness: 0.0,
        threshold: 255.0,
        noise: 0.0,
        distribution: Distribution::Uniform,
        monochromatic: false,
        seed: 0,
        depth_map: None,
    }
}

/// A document of 200 x 100 px, black on the left half and white on the right.
pub(super) const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 100 };

pub(super) fn halves() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    s.fill_rect(Rect::new(100, 0, 200, 100), &[1.0]);
    s
}

/// The 8-bit values of the row through the middle.
pub(super) fn middle_row(s: &Surface) -> Vec<i32> {
    s.read_region(Rect::new(0, 50, 200, 51)).iter().map(|v| (v * 255.0).round() as i32).collect()
}

#[test]
fn an_edge_gets_the_measured_ramp() {
    let ramps: [(f32, &[i32]); 4] = [
        (5.0, &[82, 172]),
        (8.0, &[21, 61, 105, 149, 193, 233]),
        (10.0, &[2, 17, 44, 77, 110, 144, 177, 210, 237, 252]),
        (15.0, &[1, 7, 19, 35, 55, 76, 96, 117, 137, 158, 178, 199, 219, 235, 247, 253]),
    ];
    for (radius, ramp) in ramps {
        let row = middle_row(&apply_in(&halves(), &lens(radius), CANVAS, CANVAS, None, CANVAS));
        let first = 100 - ramp.len() / 2;
        for (x, want) in (first..).zip(ramp) {
            assert!((row[x] - want).abs() <= 4, "radius {radius} at {x}: {} instead of {want}", row[x]);
        }
    }
    for (radius, width) in [(5.0, 2), (8.0, 6), (10.0, 10), (15.0, 16), (20.0, 21), (30.0, 32usize)] {
        let row = middle_row(&apply_in(&halves(), &lens(radius), CANVAS, CANVAS, None, CANVAS));
        let blurred = row.iter().filter(|v| (1..255).contains(*v)).count();
        assert!(blurred.abs_diff(width) <= 1, "radius {radius}: {blurred} px instead of {width}");
    }
    for radius in [1.0, 2.0, 3.0] {
        assert!(apply_in(&halves(), &lens(radius), CANVAS, CANVAS, None, CANVAS) == halves(), "radius {radius} changes nothing");
    }
}

#[test]
fn a_white_block_keeps_its_brightness() {
    let mut block = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    block.fill_rect(Rect::new(96, 46, 105, 55), &[1.0]);
    let out = apply_in(&block, &lens(15.0), CANVAS, CANVAS, None, CANVAS);
    let sum: f32 = out.read_region(CANVAS).iter().sum();
    assert!((sum - 81.0).abs() < 0.8, "{sum}");
    let peak = out.pixel(100, 50)[0] * 255.0;
    assert!((peak - 116.0).abs() <= 4.0, "{peak}");
}
