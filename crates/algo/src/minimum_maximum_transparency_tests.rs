//! #30886, #30771: on a layer with transparency Minimum grows the opaque area and Maximum shrinks it, and fully
//! transparent pixels do not count for the colour.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, Preserve, apply_in};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 90, y1: 60 };
const SHAPES: [Preserve; 2] = [Preserve::Squareness, Preserve::Roundness];

const CLEAR: [i32; 4] = [0; 4];
const RED: [i32; 4] = [255, 0, 0, 255];
const GREEN: [i32; 4] = [0, 255, 0, 255];

/// An opaque red 30 x 30 square, a single opaque green pixel at (45, 10), and a half transparent blue square with an
/// opaque yellow pixel at (65, 35), as in the measured picture.
fn picture() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(Rect::new(5, 5, 35, 35), &[1.0, 0.0, 0.0, 1.0]);
    s.write_pixel(45, 10, &[0.0, 1.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(50, 20, 80, 50), &[0.0, 0.0, 1.0, 128.0 / 255.0]);
    s.write_pixel(65, 35, &[1.0, 1.0, 0.0, 1.0]);
    s
}

/// The filter with radius 1.
fn run(s: &Surface, max: bool, preserve: Preserve) -> Surface {
    let params = if max { FilterParams::Maximum { radius: 1.0, preserve } } else { FilterParams::Minimum { radius: 1.0, preserve } };
    apply_in(s, &params, CANVAS, CANVAS, None, CANVAS)
}

/// The pixel in levels; the colour of a fully transparent one is not looked at.
fn at(s: &Surface, x: i32, y: i32) -> [i32; 4] {
    let px = s.rgba(x, y).map(|v| (v * 255.0).round() as i32);
    if px[3] == 0 { CLEAR } else { px }
}

fn count(s: &Surface, area: Rect, wanted: [i32; 4]) -> usize {
    (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))).filter(|&(x, y)| at(s, x, y) == wanted).count()
}

#[test]
fn minimum_grows_the_opaque_area_in_its_own_colour() {
    for preserve in SHAPES {
        let out = run(&picture(), false, preserve);
        assert_eq!([at(&out, 4, 20), at(&out, 3, 20)], [RED, CLEAR], "{preserve:?}: beside the square");
        // The disc of Roundness need not cover this pixel to the last level.
        let [r, g, b, opacity] = at(&out, 46, 10);
        assert!([r, g, b] == GREEN[..3] && opacity > 240, "{preserve:?}: beside the single pixel, opacity {opacity}");
        assert_eq!(at(&out, 65, 35), [0, 0, 0, 255], "{preserve:?}: the opaque pixel in the half transparent square");
    }
    let out = run(&picture(), false, Preserve::Squareness);
    assert_eq!(count(&out, Rect::new(0, 0, 40, 40), RED), 32 * 32);
    assert_eq!(count(&out, Rect::new(41, 5, 49, 15), GREEN), 3 * 3);
    assert_eq!(count(&out, CANVAS, [0, 0, 0, 255]), 3 * 3, "the opaque pixel spreads its opacity");
    assert_eq!(count(&out, CANVAS, [0, 0, 255, 128]), 32 * 32 - 3 * 3);
}

#[test]
fn maximum_shrinks_the_opaque_area() {
    for preserve in SHAPES {
        let out = run(&picture(), true, preserve);
        assert_eq!(count(&out, Rect::new(0, 0, 40, 40), RED), 28 * 28, "{preserve:?}");
        assert_eq!(at(&out, 45, 10), CLEAR, "{preserve:?}: the single pixel is gone");
        assert_eq!(at(&out, 65, 35), [255, 255, 255, 128], "{preserve:?}");
        assert_eq!(at(&out, 49, 30), CLEAR, "{preserve:?}: just outside the half transparent square");
    }
    let out = run(&picture(), true, Preserve::Squareness);
    assert_eq!(count(&out, CANVAS, [255, 255, 255, 128]), 3 * 3);
}

/// An opaque layer stays opaque up to the edge of the canvas, with the colours of a layer that has no transparency.
#[test]
fn an_opaque_layer_keeps_its_result() {
    for (max, preserve) in [(false, SHAPES[0]), (false, SHAPES[1]), (true, SHAPES[0]), (true, SHAPES[1])] {
        let [opaque, plain] = [true, false].map(|alpha| {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, alpha));
            for (x, y) in (0..CANVAS.y1).flat_map(|y| (0..CANVAS.x1).map(move |x| (x, y))) {
                let colour = [(x * 37 % 256) as f32 / 255.0, (y * 53 % 256) as f32 / 255.0, ((x + y) * 11 % 256) as f32 / 255.0, 1.0];
                s.write_pixel(x, y, &colour[..if alpha { 4 } else { 3 }]);
            }
            run(&s, max, preserve)
        });
        for (x, y) in (0..CANVAS.y1).flat_map(|y| (0..CANVAS.x1).map(move |x| (x, y))) {
            assert_eq!(opaque.rgba(x, y), plain.rgba(x, y), "maximum {max}, {preserve:?}, ({x}, {y})");
        }
    }
}
