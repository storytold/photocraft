//! #29753: Emboss reads fully transparent pixels as the gray of a flat area, not as the colour stored under them.

use photocraft_color::PixelFormat;

use super::*;

const AREA: Rect = Rect::new(0, 0, 64, 64);
const SQUARE: Rect = Rect::new(16, 16, 48, 48);

/// An opaque square of `color` on an empty layer that stores `hidden` under its empty pixels, embossed at angle 0.
fn embossed(format: PixelFormat, hidden: &[f32], color: &[f32]) -> Surface {
    let mut s = Surface::new(format);
    s.fill_rect(AREA, hidden);
    s.fill_rect(SQUARE, color);
    let out = apply_in(&s, &FilterParams::Emboss { angle: 0.0, height: 2.0, amount: 100.0 }, AREA, AREA, None, AREA);
    let alpha = format.channels() - 1;
    for (x, y) in [(0, 0), (15, 30), (16, 30), (47, 30), (48, 30)] {
        assert_eq!(out.pixel(x, y)[alpha], s.pixel(x, y)[alpha], "alpha at {x},{y}");
    }
    out
}

/// The left border, the middle and the right border of the square, first channel in levels of 255.
fn levels(s: &Surface) -> [i32; 3] {
    [16, 30, 47].map(|x| (s.pixel(x, 30)[0] * 255.0).round() as i32)
}

#[test]
fn a_mid_gray_square_has_no_relief_at_its_outline() {
    let gray = 128.0 / 255.0;
    assert_eq!(levels(&embossed(PixelFormat::RGBA8, &[0.0; 4], &[gray, gray, gray, 1.0])), [128; 3]);
}

#[test]
fn opposite_borders_move_in_opposite_directions_whatever_colour_is_hidden() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let want = levels(&embossed(PixelFormat::RGBA8, &[0.0; 4], &red));
    // Red is darker than mid gray.
    assert!(want[0] < 128 && want[1] == 128 && want[2] > 128, "{want:?}");
    for hidden in [[1.0, 1.0, 1.0, 0.0], [0.1, 0.9, 0.3, 0.0]] {
        assert_eq!(levels(&embossed(PixelFormat::RGBA8, &hidden, &red)), want, "hidden {hidden:?}");
    }
}

/// In CMYK the gray of a flat area is mixed from inks; a square of it has no relief either.
#[test]
fn a_square_of_the_flat_gray_has_no_relief_in_cmyk() {
    let flat = embossed(PixelFormat::CMYKA8, &[0.0; 5], &[0.2, 0.6, 0.1, 0.3, 1.0]).pixel(30, 30);
    let out = embossed(PixelFormat::CMYKA8, &[0.0; 5], &flat);
    for x in [16, 47] {
        assert_eq!(out.pixel(x, 30), out.pixel(30, 30), "x {x}");
    }
}

/// A float layer stores the flat gray unrounded, through its colour model: in CMYK that is inks whose
/// brightness need not be 0.5, and a square of it still has no relief.
#[test]
fn a_square_of_the_flat_gray_has_no_relief_in_float_cmyk() {
    let format = PixelFormat::new(photocraft_color::ColorMode::Cmyk, photocraft_color::SampleType::F32, true);
    let flat = photocraft_raster::from_rgba(&format, [0.5, 0.5, 0.5, 1.0]);
    let out = embossed(format, &[0.0; 5], &flat);
    for x in [16, 47] {
        assert_eq!(out.pixel(x, 30), out.pixel(30, 30), "x {x}");
    }
}

/// Not measured: a partly transparent pixel keeps counting with its stored colour.
#[test]
fn a_partly_transparent_neighbour_counts_with_its_colour() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let [left, _, right] = levels(&embossed(PixelFormat::RGBA8, &[1.0, 0.0, 0.0, 0.5], &red));
    assert_eq!([left, right], [128; 2]);
}
