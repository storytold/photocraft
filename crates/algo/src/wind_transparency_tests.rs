//! Wind and Blast on a layer with transparency: a transparent pixel counts as white (#32460).

use super::*;
use photocraft_color::{PixelFormat, SampleType};

const CANVAS: Rect = Rect::new(0, 0, 96, 64);
const SQUARE: Rect = Rect::new(32, 16, 64, 48);

/// A red square on a transparent layer whose clear pixels store `hidden`.
fn square(hidden: f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.fill_rect(CANVAS, &[hidden, hidden, hidden, 0.0]);
    s.fill_rect(SQUARE, &[1.0, 0.0, 0.0, 1.0]);
    s
}

#[test]
fn the_transparent_area_streaks_into_the_painted_one() {
    for (method, from_right) in [(WindMethod::Blast, true), (WindMethod::Blast, false), (WindMethod::Wind, true), (WindMethod::Wind, false)] {
        let case = format!("{method:?} from right {from_right}");
        let filter = FilterParams::Wind { method, from_right, seed: 1 };
        let run = |hidden, tile| apply_tiled(&square(hidden), &filter, CANVAS, CANVAS, None, tile, Some(CANVAS));
        let out = run(0.0, 256);
        let mut thinned = 0;
        for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
            let px = out.pixel(x, y);
            if SQUARE.contains(x, y) {
                assert_eq!(px[..3], [1.0, 0.0, 0.0], "{case}: the square keeps its colour at {x}, {y}");
                thinned += usize::from(px[3] < 1.0);
            } else {
                assert_eq!(px[3], 0.0, "{case}: nothing is painted outside the square at {x}, {y}");
            }
        }
        assert!(thinned > 0, "{case}: the square is blown away");
        let upwind = if from_right { SQUARE.x1 - 1 } else { SQUARE.x0 };
        assert!((SQUARE.y0..SQUARE.y1).any(|y| out.pixel(upwind, y)[3] < 1.0), "{case}: from the side the wind comes from");
        assert_eq!(run(0.0, 7).read_region(CANVAS), out.read_region(CANVAS), "{case}: tiles");
        // The colour stored in clear pixels has no say.
        for hidden in [0.5, 1.0] {
            assert_eq!(run(hidden, 256).read_region(SQUARE), out.read_region(SQUARE), "{case}: {hidden} stored in the clear pixels");
        }
    }
}

/// In 32 bit a sample can be brighter than the white a transparent pixel counts as.
#[test]
fn a_sample_brighter_than_white_paints_nothing_on_the_transparent_area() {
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    src.fill_rect(CANVAS, &[2.0, 2.0, 2.0, 0.0]);
    src.fill_rect(SQUARE, &[4.0, 4.0, 4.0, 1.0]);
    for (method, from_right) in [(WindMethod::Blast, true), (WindMethod::Blast, false), (WindMethod::Wind, true), (WindMethod::Wind, false)] {
        let filter = FilterParams::Wind { method, from_right, seed: 1 };
        let out = apply_tiled(&src, &filter, CANVAS, CANVAS, None, 256, Some(CANVAS));
        for (x, y) in (CANVAS.y0..CANVAS.y1).flat_map(|y| (CANVAS.x0..CANVAS.x1).map(move |x| (x, y))) {
            let alpha = f32::from(u8::from(SQUARE.contains(x, y)));
            assert_eq!(out.pixel(x, y)[3], alpha, "{method:?} from right {from_right} at {x}, {y}");
        }
    }
}
