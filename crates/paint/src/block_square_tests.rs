//! #17667: the Eraser's Block fills the square [`block_square`] gives around each pointer position,
//! whatever else the brush carries.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::StrokePoint;
use crate::brush::{BrushSettings, TipShape};
use crate::render::{block_square, render_stroke};
use crate::tile::GrayTile;

/// The Block brush of `edge` document pixels, as `paint.pencil` builds it.
fn block(edge: f32) -> BrushSettings {
    BrushSettings { size: edge, aliased: true, square: true, pressure_size: false, pressure_opacity: false, spacing: 0.25, ..Default::default() }
}

/// The painted pixels' bounds `[x0, y0, x1, y1]` (exclusive ends), after checking every pixel is painted or not.
fn painted(b: &BrushSettings, points: &[(f64, f64)]) -> [i32; 4] {
    let mut s = Surface::with_default(PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
    let points: Vec<StrokePoint> = points.iter().map(|&(x, y)| StrokePoint::new(x, y, 1.0)).collect();
    render_stroke(&mut s, b, &points, None, false, 1.0);
    let mut r = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for y in 0..256 {
        for x in 0..256 {
            let c = 1.0 - s.rgba(x, y)[0];
            assert!(c == 0.0 || c == 1.0, "partial coverage {c} at ({x},{y})");
            if c == 1.0 {
                r = [r[0].min(x), r[1].min(y), r[2].max(x + 1), r[3].max(y + 1)];
            }
        }
    }
    r
}

fn square(x: f64, y: f64, edge: f32) -> [i32; 4] {
    block_square(x, y, edge).map(|v| v as i32)
}

#[test]
fn a_sampled_tip_does_not_trim_the_block_square() {
    let b = BrushSettings { tip: TipShape::Sampled(GrayTile::from_fn(128, 128, |_, _| 1.0)).into(), ..block(128.0) };
    assert_eq!(painted(&b, &[(100.0, 100.0)]), square(100.0, 100.0, 128.0));
}

#[test]
fn a_block_line_at_400_percent_ends_on_the_pointer_square() {
    let (a, z) = ((100.25, 100.25), (110.25, 100.25));
    let [ax0, ay0, _, ay1] = square(a.0, a.1, 4.0);
    let [_, _, zx1, _] = square(z.0, z.1, 4.0);
    assert_eq!(painted(&block(4.0), &[a, z]), [ax0, ay0, zx1, ay1]);
}

/// The dabs one pixel apart stop short of the line's end (109.8): it still gets the pointer's square.
#[test]
fn a_block_line_that_spacing_does_not_end_on_still_ends_on_the_pointer_square() {
    let (a, z) = ((100.8, 100.25), (110.7, 100.25));
    let [ax0, ay0, _, ay1] = square(a.0, a.1, 4.0);
    let [_, _, zx1, _] = square(z.0, z.1, 4.0);
    assert!(zx1 > square(109.8, z.1, 4.0)[2], "the end's square reaches past the last spaced dab's");
    assert_eq!(painted(&block(4.0), &[a, z]), [ax0, ay0, zx1, ay1]);
}
