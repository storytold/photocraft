//! #30888: Minimum with Preserve: Roundness is the mirror of Maximum, with the same soft disc.

use photocraft_color::SampleType;

use crate::maximum_roundness_tests::{AREA, MEASURED, assert_disc, level, picture, round};

#[test]
fn a_black_pixel_grows_into_the_measured_disc() {
    for depth in [SampleType::U8, SampleType::U16] {
        let dot = picture(depth, |x, y| f32::from(u8::from((x, y) != (20, 15))));
        for (radius, white) in MEASURED {
            assert_disc(&round(&dot, radius, false), white.map(|v| 255 - v), 4, &format!("{depth:?}, radius {radius}"));
        }
    }
    let on_gray = |radius| round(&picture(SampleType::U8, |x, y| if (x, y) == (20, 15) { 0.0 } else { 128.0 / 255.0 }), radius, false);
    assert_disc(&on_gray(1.0), [4, 58, 128, 128, 128, 128, 128, 128], 3, "on gray, radius 1");
    assert_disc(&on_gray(0.5), [70, 118, 128, 128, 128, 128, 128, 128], 3, "on gray, radius 0.5");
}

#[test]
fn minimum_is_maximum_of_the_inverted_picture() {
    let texture = |x: i32, y: i32| ((x * 37 + y * 101 + x * y) % 256) as f32 / 255.0;
    for radius in [0.5, 1.5, 3.0, 6.3] {
        let dark = round(&picture(SampleType::U8, texture), radius, false);
        let bright = round(&picture(SampleType::U8, |x, y| 1.0 - texture(x, y)), radius, true);
        for y in AREA.y0..AREA.y1 {
            for x in AREA.x0..AREA.x1 {
                assert!((level(&dark, x, y) + level(&bright, x, y) - 255).abs() <= 1, "radius {radius} at ({x}, {y})");
            }
        }
    }
}
