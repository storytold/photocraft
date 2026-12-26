//! #31988: Smart Blur leaves alpha as it is, and transparent pixels do not darken the colours next to them.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BlurQuality, FilterParams, SmartBlurMode, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 40 };

fn blurred(threshold: f32, layer: &impl Fn(i32, i32) -> [f32; 4]) -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    for (x, y) in pixels() {
        surface.write_pixel(x, y, &layer(x, y));
    }
    let params = FilterParams::SmartBlur { radius: 3.0, threshold, quality: BlurQuality::High, mode: SmartBlurMode::Normal };
    apply_tiled(&surface, &params, CANVAS, CANVAS, None, 32, Some(CANVAS))
}

fn pixels() -> impl Iterator<Item = (i32, i32)> {
    (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y)))
}

#[test]
fn a_dark_shape_keeps_its_outline_like_a_red_one() {
    for color in [[0.0, 0.0, 0.0], [10.0 / 255.0; 3], [1.0, 0.0, 0.0]] {
        let shape = |x: i32, y: i32| if (10..30).contains(&x) && y > 7 { [color[0], color[1], color[2], 1.0] } else { [0.0; 4] };
        for threshold in [25.0, 100.0] {
            let out = blurred(threshold, &shape);
            for (x, y) in pixels() {
                let (got, want) = (out.rgba(x, y), shape(x, y));
                assert_eq!(got[3], want[3], "{color:?}, threshold {threshold}, ({x}, {y}): alpha");
                assert!(want[3] == 0.0 || (0..3).all(|c| (got[c] - want[c]).abs() < 0.5 / 255.0), "{color:?}, ({x}, {y}): {got:?}");
            }
        }
    }
}

#[test]
fn the_colour_is_smoothed_inside_a_shape_only() {
    // One darker column in a red shape, on nothing.
    let shape = |x: i32, _: i32| if (10..30).contains(&x) { [if x == 14 { 245.0 / 255.0 } else { 1.0 }, 0.0, 0.0, 1.0] } else { [0.0; 4] };
    let out = blurred(25.0, &shape);
    let red = |x: i32| out.rgba(x, 20)[0] * 255.0;
    assert!((250.0..254.9).contains(&red(14)) && red(13) < 254.9 && red(10) > 252.0, "{} {} {}", red(14), red(13), red(10));
    assert!((20..30).all(|x| red(x) == 255.0), "far from the column the colour stays");
}

#[test]
fn partly_transparent_pixels_keep_their_alpha_and_get_the_colours_around_them() {
    let stroke = |x: i32, y: i32| {
        let speck = if (x + y) % 3 == 0 { 0.52 } else { 0.5 };
        [speck, 0.3, 0.1, (x as f32 / 59.0 * 255.0).round() / 255.0]
    };
    let out = blurred(25.0, &stroke);
    for (x, y) in pixels() {
        assert_eq!(out.rgba(x, y)[3], stroke(x, y)[3], "({x}, {y})");
    }
    assert!((30..50).all(|x| (out.rgba(x, 20)[0] - 0.507).abs() < 0.006), "the specks are gone");
}
