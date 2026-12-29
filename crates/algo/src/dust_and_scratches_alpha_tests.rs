//! Dust & Scratches changes only colours: alpha stays, fully transparent pixels stay and don't
//! count as neighbours (#29531). The marked values were measured in the reference application at
//! radius 1, threshold 0.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 100, y1: 60 };
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const EMPTY: [u8; 4] = [0; 4];

fn paint(s: &mut Surface, r: Rect, c: [u8; 4]) {
    s.fill_rect(r, &c.map(|v| f32::from(v) / 255.0));
}

fn dot(s: &mut Surface, x: i32, y: i32, c: [u8; 4]) {
    paint(s, Rect::new(x, y, x + 1, y + 1), c);
}

fn at(s: &Surface, x: i32, y: i32) -> [u8; 4] {
    s.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

fn dust(s: &Surface, radius: f32) -> Surface {
    apply(s, &FilterParams::DustAndScratches { radius, threshold: 0.0 }, AREA, AREA, None)
}

/// Squares and specks on a transparent layer, as in the issue.
fn document() -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    paint(&mut s, Rect::new(10, 10, 40, 40), RED);
    for (x, y, c) in [(60, 10, GREEN), (61, 11, BLUE), (62, 10, GREEN), (90, 5, [255, 255, 255, 128])] {
        dot(&mut s, x, y, c);
    }
    paint(&mut s, Rect::new(50, 20, 65, 35), [0, 0, 255, 128]);
    dot(&mut s, 57, 27, YELLOW);
    paint(&mut s, Rect::new(75, 20, 90, 35), [255, 255, 255, 77]);
    dot(&mut s, 82, 27, [105, 105, 105, 131]);
    s
}

#[test]
fn transparent_neighbours_do_not_count_at_radius_1() {
    let (before, after) = (document(), dust(&document(), 1.0));
    let unchanged = [(10, 10), (9, 10), (9, 9), (60, 10), (62, 10), (61, 10), (90, 5)];
    for (x, y) in unchanged {
        assert_eq!(at(&after, x, y), at(&before, x, y), "({x}, {y}) stays");
    }
    assert_eq!(at(&after, 61, 10), EMPTY);
    assert_eq!(at(&after, 61, 11), GREEN, "the blue speck takes the green of its two neighbours");
    assert_eq!(at(&after, 57, 27), BLUE, "the speck takes the square's colour and keeps its alpha");
    assert_eq!(at(&after, 82, 27), [255, 255, 255, 131]);
}

/// A damaged 32-bit file can hold such an alpha.
#[test]
fn a_lone_pixel_whose_alpha_is_not_a_number_keeps_its_colour() {
    let mut s = Surface::new(PixelFormat::RGBA32F);
    s.fill_rect(Rect::new(20, 20, 21, 21), &[0.25, 0.5, 0.75, f32::NAN]);
    for radius in [1.0, 2.0, 9.0] {
        let after = dust(&s, radius);
        assert_eq!(after.pixel(20, 20)[..3], [0.25, 0.5, 0.75], "radius {radius}");
        assert_eq!(after.pixel(21, 20), s.pixel(21, 20), "the empty pixel beside it, radius {radius}");
    }
}

#[test]
fn alpha_and_empty_pixels_stay_at_every_radius() {
    let before = document();
    for radius in [1.0, 2.0, 3.0, 9.0] {
        let after = dust(&before, radius);
        for (x, y) in (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))) {
            let (b, a) = (at(&before, x, y), at(&after, x, y));
            assert_eq!(a[3], b[3], "alpha at ({x}, {y}), radius {radius}");
            assert!(b[3] != 0 || a == b, "empty pixel ({x}, {y}), radius {radius}: {a:?}");
        }
        assert_eq!(at(&after, 90, 5), at(&before, 90, 5), "a lone speck keeps its colour at radius {radius}");
        assert_eq!(at(&after, 57, 27), BLUE, "radius {radius}");
    }
}
