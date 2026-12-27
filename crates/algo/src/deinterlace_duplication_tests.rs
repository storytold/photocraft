//! De-Interlace with Duplication: which kept row fills each removed one.

use crate::{FilterParams, apply};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

#[test]
fn odd_lines_copy_the_row_below_and_a_last_row_stays() {
    let area = Rect::new(0, 0, 1, 23);
    // A selection-like rectangle one row in from each end: parity counts from its top.
    for bounds in [area, Rect::new(0, 1, 1, 22)] {
        let mut src = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        for y in area.y0..area.y1 {
            src.fill_rect(Rect::new(0, y, 1, y + 1), &[(y * 10 + 7) as f32 / 255.0]);
        }
        let out = apply(&src, &FilterParams::DeInterlace { eliminate_even: false, interpolate: false }, area, bounds, None);
        for y in area.y0..area.y1 {
            let row = y - bounds.y0;
            let removed = bounds.contains(0, y) && row % 2 == 0 && y + 1 < bounds.y1;
            let from = if removed { y + 1 } else { y };
            assert_eq!(out.pixel(0, y), src.pixel(0, from), "bounds={bounds:?}, y={y}");
        }
    }
}
