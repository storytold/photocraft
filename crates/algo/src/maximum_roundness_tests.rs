//! #30770: Maximum with Preserve: Roundness spreads by a disc with a soft rim, as measured in the reference application.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, Preserve, apply_in};

pub(crate) const AREA: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 30 };

/// The level at (0,0), (1,0), (1,1), (2,0), (2,1), (2,2), (3,0), (3,1) and (3,2) from a white pixel on black, by radius.
pub(crate) const MEASURED: [(f32, [i32; 8]); 10] = [
    (0.2, [34, 0, 0, 0, 0, 0, 0, 0]),
    (0.5, [114, 18, 0, 0, 0, 0, 0, 0]),
    (0.7, [168, 54, 0, 0, 0, 0, 0, 0]),
    (1.0, [246, 138, 0, 0, 0, 0, 0, 0]),
    (1.2, [255, 204, 44, 4, 0, 0, 0, 0]),
    (1.5, [255, 250, 120, 54, 0, 0, 0, 0]),
    (2.0, [255, 255, 250, 194, 34, 0, 0, 0]),
    (2.3, [255, 255, 255, 250, 108, 72, 28, 0]),
    (2.5, [255, 255, 255, 255, 176, 122, 78, 2]),
    (3.0, [255, 255, 255, 255, 255, 250, 214, 88]),
];
pub(crate) const OFFSETS: [(i32, i32); 8] = [(1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (3, 0), (3, 1), (3, 2)];

/// A gray picture in which `level` gives the value of each pixel, 0 to 1.
pub(crate) fn picture(depth: SampleType, level: impl Fn(i32, i32) -> f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
    for y in AREA.y0..AREA.y1 {
        for x in AREA.x0..AREA.x1 {
            s.write_pixel(x, y, &[level(x, y)]);
        }
    }
    s
}

pub(crate) fn round(s: &Surface, radius: f32, max: bool) -> Surface {
    let preserve = Preserve::Roundness;
    let filter = if max { FilterParams::Maximum { radius, preserve } } else { FilterParams::Minimum { radius, preserve } };
    apply_in(s, &filter, AREA, AREA, None, AREA)
}

pub(crate) fn level(s: &Surface, x: i32, y: i32) -> i32 {
    (s.pixel(x, y)[0] * 255.0).round() as i32
}

/// The levels of `s` at the measured offsets from (20, 15), the same in all eight directions.
#[track_caller]
pub(crate) fn assert_disc(s: &Surface, want: [i32; 8], within: i32, what: &str) {
    for ((dx, dy), want) in OFFSETS.into_iter().zip(want) {
        for (dx, dy) in [(dx, dy), (-dx, dy), (dx, -dy), (-dx, -dy), (dy, dx), (-dy, dx), (dy, -dx), (-dy, -dx)] {
            let got = level(s, 20 + dx, 15 + dy);
            assert!((got - want).abs() <= within, "{what} at ({dx}, {dy}): {got}, not {want}");
        }
    }
}

#[test]
fn a_white_pixel_grows_into_the_measured_disc() {
    for depth in [SampleType::U8, SampleType::U16] {
        let dot = picture(depth, |x, y| f32::from(u8::from((x, y) == (20, 15))));
        for (radius, want) in MEASURED {
            let grown = round(&dot, radius, true);
            assert_eq!(level(&grown, 20, 15), 255);
            assert_disc(&grown, want, 3, &format!("{depth:?}, radius {radius}"));
        }
    }
    // Between gray and the brighter pixel the shares are the same.
    let on_gray = round(&picture(SampleType::U8, |x, y| if (x, y) == (20, 15) { 1.0 } else { 128.0 / 255.0 }), 1.0, true);
    assert_disc(&on_gray, [250, 196, 128, 128, 128, 128, 128, 128], 3, "on gray");
}

/// The shares of several pixels add up, so an edge stays sharp and moves by whole pixels.
#[test]
fn a_straight_edge_moves_and_stays_white() {
    let half = picture(SampleType::U8, |x, _| if x >= 20 { 1.0 } else { 0.0 });
    for (radius, moved) in [(1.0, 1), (2.5, 3), (3.0, 3), (7.0, 7)] {
        let grown = round(&half, radius, true);
        assert_eq!((level(&grown, 20 - moved, 15), level(&grown, 19 - moved, 15)), (255, 0), "radius {radius}");
    }
}

#[test]
fn the_corner_of_a_square_is_as_round_as_measured() {
    let square = picture(SampleType::U8, |x, y| if (15..25).contains(&x) && (12..22).contains(&y) { 1.0 } else { 0.0 });
    let grown = round(&square, 3.0, true);
    for (y, want) in [(9, [0, 0, 88, 255, 255, 255]), (10, [0, 88, 255, 255, 255, 255])] {
        let row = [11, 12, 13, 14, 15, 16].map(|x| level(&grown, x, y));
        assert!(row.iter().zip(want).all(|(got, want)| (got - want).abs() <= 3), "row {y}: {row:?}, not {want:?}");
    }
}

/// Each level counts for itself: of two brighter pixels on the rim the brighter one gives its share of the levels that only
/// it reaches.
#[test]
fn several_levels_on_the_rim_add_up_one_by_one() {
    let share = |radius: f32| level(&round(&picture(SampleType::U16, |x, y| f32::from(u8::from((x, y) == (20, 15)))), radius, true), 21, 16) as f32 / 255.0;
    let two = picture(SampleType::U16, |x, y| {
        if (x, y) == (21, 16) {
            0.8
        } else if (x, y) == (19, 14) {
            0.4
        } else {
            0.1
        }
    });
    let part = share(0.7);
    let want = 0.1 + part * (0.8 - 0.4) + 2.0 * part * (0.4 - 0.1);
    let got = round(&two, 0.7, true).pixel(20, 15)[0];
    assert!((got - want).abs() < 0.01, "{got}, not {want}");
}
