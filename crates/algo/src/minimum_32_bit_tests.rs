//! #30890: in 32 bits Minimum takes the square for Preserve: Roundness too. Maximum keeps its disc of whole pixels there.

use photocraft_color::SampleType;

use crate::maximum_roundness_tests::{AREA, picture, round};
use crate::{FilterParams, Preserve, apply_in};

#[test]
fn roundness_is_the_square_for_minimum_only() {
    let texture = picture(SampleType::F32, |x, y| ((x * 37 + y * 101 + x * y) % 256) as f32 / 100.0);
    for (radius, whole) in [(0.5, 1.0), (1.0, 1.0), (2.0, 2.0)] {
        let square = apply_in(&texture, &FilterParams::Minimum { radius: whole, preserve: Preserve::Squareness }, AREA, AREA, None, AREA);
        assert!(round(&texture, radius, false).read_region(AREA) == square.read_region(AREA), "radius {radius}");
    }
    let grown = round(&picture(SampleType::F32, |x, y| f32::from(u8::from((x, y) == (20, 15)))), 2.0, true);
    let corner = [(22, 16), (22, 17)].map(|(x, y)| grown.pixel(x, y)[0]);
    assert_eq!(corner, [1.0, 0.0], "whole pixels, without the corner of the square");
}
