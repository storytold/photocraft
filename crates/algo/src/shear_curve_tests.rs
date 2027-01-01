//! #31924: [`ShearCurve`] is the curve the Shear filter bends the rows along, so the dialog can draw that one.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, ShearCurve, UndefinedAreas, apply_tiled};

/// Every row's shift in the filter's result is the curve's offset at that row, in half-heights.
#[test]
fn the_rows_move_by_the_curve() {
    let canvas = Rect::new(0, 0, 256, 128);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for x in canvas.x0..canvas.x1 {
        source.fill_rect(Rect::new(x, canvas.y0, x + 1, canvas.y1), &[x as f32 / 512.0, 0.5, 0.0, 1.0]);
    }
    let points = [[1.0, 0.1], [0.0, -0.2], [0.3, 0.45], [0.7, -0.3], [0.300_000_1, 0.9]];
    let params = FilterParams::Shear { points: points.to_vec(), undefined: UndefinedAreas::Repeat };
    let out = apply_tiled(&source, &params, canvas, canvas, None, 256, Some(canvas));
    let curve = ShearCurve::new(&points);
    assert_eq!(curve.points().len(), 4, "sorted, and the point 1e-7 after another dropped: {:?}", curve.points());
    for y in 0..128 {
        let shift = curve.at(f64::from(y) / 127.0) * 64.0;
        let shown = f64::from(out.pixel(128, y)[0]) * 512.0;
        assert!((shown - (128.0 - shift)).abs() < 0.05, "row {y}: column {shown}, the curve says {}", 128.0 - shift);
    }
}

#[test]
fn the_curve_is_limited_as_the_filter_reads_it() {
    let curve = ShearCurve::new(&[[-1.0, 3.0], [2.0, -3.0]]);
    assert_eq!(curve.points(), [[0.0, 1.0], [1.0, -1.0]]);
    assert_eq!((curve.at(-0.5), curve.at(0.5), curve.at(2.0)), (1.0, 0.0, -1.0), "a straight line, flat past the ends");
    assert_eq!(ShearCurve::new(&[]).at(0.5), 0.0);
    // A NaN point is left out instead of breaking the evaluation.
    assert_eq!(ShearCurve::new(&[[f32::NAN, 0.0]]).at(0.5), 0.0);
    assert_eq!(ShearCurve::new(&[[0.0, 0.5], [0.5, f32::NAN], [1.0, 0.5]]).at(0.5), 0.5);
}
