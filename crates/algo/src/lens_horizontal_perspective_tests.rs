//! #30698: a positive Horizontal Perspective makes the left side taller, a negative one the right side.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{LensCorrection, correct};

const FRAME: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

/// The height of a centred red square on white near its left and its right edge.
fn heights(horizontal: f64) -> [usize; 2] {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(FRAME, &[1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(150, 100, 250, 200), &[1.0, 0.0, 0.0]);
    let out = correct(&s, FRAME, &LensCorrection { horizontal, ..Default::default() });
    let height = |x: i32| (0..FRAME.y1).filter(|&y| out.pixel(x, y)[1] < 0.5 && out.pixel(x, y)[0] > 0.5).count();
    let columns: Vec<i32> = (0..FRAME.x1).filter(|&x| height(x) > 50).collect();
    let (Some(first), Some(last)) = (columns.first(), columns.last()) else { panic!("no square at {horizontal}") };
    [height(first + 2), height(last - 2)]
}

#[test]
fn the_slider_turns_the_side_it_names_towards_the_viewer() {
    let [left, right] = heights(50.0);
    assert!(left > right + 5, "left {left}, right {right}");
    assert_eq!(heights(-50.0), [right, left], "a negative value mirrors it");
    assert_eq!(heights(0.0), [100, 100]);
}
