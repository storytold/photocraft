//! #31986 and #31987: Edge Only and Overlay Edge of Smart Blur mark an edge with one line of white pixels, and Overlay Edge
//! draws them on the blurred image.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BlurQuality, FilterParams, SmartBlurMode, apply_tiled};

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 200, y1: 100 };

/// The picture of the issues: stripes 2 px wide of 100 and 120, below of 100 and 160, then black, then white.
fn picture(x: i32, y: i32) -> [f32; 4] {
    let level = match x {
        0..100 if x / 2 % 2 == 0 => 100.0,
        0..100 => [120.0, 160.0][usize::from(y >= 50)],
        100..150 => 0.0,
        _ => 255.0,
    };
    let v = level / 255.0;
    [v, v, v, 1.0]
}

fn blurred(mode: ColorMode, smart: SmartBlurMode, threshold: f32, quality: BlurQuality, picture: impl Fn(i32, i32) -> [f32; 4]) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(mode, SampleType::U8, true));
    for (x, y) in pixels() {
        let px = photocraft_raster::from_rgba(&surface.format(), picture(x, y));
        surface.write_pixel(x, y, &px);
    }
    apply_tiled(&surface, &FilterParams::SmartBlur { radius: 3.0, threshold, quality, mode: smart }, CANVAS, CANVAS, None, 64, Some(CANVAS))
}

fn pixels() -> impl Iterator<Item = (i32, i32)> {
    (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y)))
}

/// The columns of row `y` that are white.
fn white(out: &Surface, y: i32) -> Vec<i32> {
    (CANVAS.x0..CANVAS.x1).filter(|x| out.rgba(*x, y) == [1.0; 4]).collect()
}

#[test]
fn an_edge_marks_the_pixel_to_its_left_or_above_it() {
    for quality in [BlurQuality::Low, BlurQuality::High] {
        let out = blurred(ColorMode::Rgb, SmartBlurMode::EdgeOnly, 25.0, quality, picture);
        assert_eq!(white(&out, 20), [99, 149], "stripes of 100 and 120 have no edge, black and white one each");
        let stripes: Vec<i32> = (0..100).filter(|x| x % 2 == 1).chain([149]).collect();
        assert_eq!(white(&out, 70), stripes, "0 255 0 255 on the stripes of 100 and 160");
    }
    // Both orders of brightness, across and down.
    for (from, to) in [([0.4, 0.4, 0.4, 1.0], [0.8, 0.8, 0.8, 1.0]), ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0])] {
        for (from, to) in [(from, to), (to, from)] {
            let across = blurred(ColorMode::Rgb, SmartBlurMode::EdgeOnly, 25.0, BlurQuality::Low, |x, _| if x < 10 { from } else { to });
            let down = blurred(ColorMode::Rgb, SmartBlurMode::EdgeOnly, 25.0, BlurQuality::Low, |_, y| if y < 10 { from } else { to });
            for (x, y) in pixels() {
                assert_eq!(across.rgba(x, y), if x == 9 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }, "across, ({x}, {y})");
                assert_eq!(down.rgba(x, y), if y == 9 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }, "down, ({x}, {y})");
            }
        }
    }
}

#[test]
fn overlay_edge_draws_the_edges_on_the_blurred_image() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        // The middle is half transparent.
        let soft = |x: i32, y: i32| if (60..70).contains(&x) { [0.3, 0.3, 0.3, 0.5] } else { picture(x, y) };
        let [normal, edges, overlay] =
            [SmartBlurMode::Normal, SmartBlurMode::EdgeOnly, SmartBlurMode::OverlayEdge].map(|smart| blurred(mode, smart, 25.0, BlurQuality::Low, soft));
        // White as a surface of this format holds it.
        let mut white_px = Surface::new(normal.format());
        white_px.write_pixel(0, 0, &photocraft_raster::from_rgba(&normal.format(), [1.0; 4]));
        let white_px = white_px.pixel(0, 0);
        let colors = white_px.len() - 1;
        for (x, y) in pixels() {
            let (blurred, got) = (normal.pixel(x, y), overlay.pixel(x, y));
            let edge = edges.pixel(x, y)[..colors] == white_px[..colors];
            assert_eq!(got[..colors], if edge { &white_px[..colors] } else { &blurred[..colors] }[..], "{mode:?}, ({x}, {y})");
            assert_eq!(got[colors], blurred[colors], "{mode:?}, ({x}, {y}): alpha");
        }
    }
    let out = blurred(ColorMode::Rgb, SmartBlurMode::OverlayEdge, 25.0, BlurQuality::Low, picture);
    assert!((20..80).all(|x| (out.rgba(x, 20)[0] * 255.0 - 110.0).abs() < 2.0), "the fine stripes are blurred");
}

#[test]
fn a_transparent_layer_keeps_its_alpha() {
    let layer = |x: i32, _: i32| if (5..15).contains(&x) { [1.0, 0.0, 0.0, 1.0] } else { [0.0; 4] };
    for smart in [SmartBlurMode::EdgeOnly, SmartBlurMode::OverlayEdge] {
        let out = blurred(ColorMode::Rgb, smart, 25.0, BlurQuality::Low, layer);
        assert_eq!(white(&out, 40), [14], "{smart:?}");
        assert!(pixels().all(|(x, y)| out.rgba(x, y)[3] == layer(x, y)[3]), "{smart:?}");
    }
}
