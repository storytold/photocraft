//! #27275: Displace with Wrap reads the last column or row alone where a shifted position falls
//! between it and the first one, as the reference application does, instead of a mix of both edges.

use std::sync::Arc;

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 256 };

/// Displace on a picture whose red is x and green is y, with a flat 8-bit map: `level` in the
/// channel of the axis that moves by `scale` percent, 128 in the other.
fn displaced(level: f32, scale: f32, vertical: bool, undefined: UndefinedAreas) -> Surface {
    displaced_by(AREA, SampleType::U8, [level / 255.0, 128.0 / 255.0], true, scale, vertical, undefined)
}

/// The same with the picture anywhere on the canvas and of any depth, like the map: the map's value (0 to 1) for the axis
/// that moves, then the other's.
fn displaced_by(area: Rect, depth: SampleType, [level, still]: [f32; 2], map_8bit: bool, scale: f32, vertical: bool, undefined: UndefinedAreas) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    let ramp: Vec<f32> = (0..256u16).flat_map(|y| (0..256u16).flat_map(move |x| [f32::from(x) / 255.0, f32::from(y) / 255.0, 0.0, 1.0])).collect();
    s.write_region(area, &ramp);
    let map = if vertical { [still, level, 0.0, 1.0] } else { [level, still, 0.0, 1.0] };
    let map = Image { rect: Rect::new(0, 0, 8, 8), ch: 4, data: map.repeat(64) };
    let (horizontal, vertical) = if vertical { (0.0, scale) } else { (scale, 0.0) };
    let params = FilterParams::Displace { horizontal, vertical, stretch: true, undefined, map: Some(Arc::new(map)), map_8bit };
    apply(&s, &params, area, area, None)
}

/// The column (or row) read at `at` along the axis that moves, on a line the seam doesn't cross.
fn read(s: &Surface, at: i32, vertical: bool) -> i32 {
    let p = if vertical { s.pixel(100, at)[1] } else { s.pixel(at, 100)[0] };
    (p * 255.0).round() as i32
}

#[test]
fn a_position_between_the_last_and_the_first_column_reads_the_last() {
    let s = displaced(0.0, 10.0, false, UndefinedAreas::Wrap);
    assert_eq!([0, 5, 12, 13].map(|x| read(&s, x, false)), [243, 248, 255, 0]);
}

#[test]
fn positions_wrapped_past_the_right_edge_blend_with_their_own_neighbour() {
    let s = displaced(255.0, 10.0, false, UndefinedAreas::Wrap);
    assert_eq!([240, 243, 245, 250, 255].map(|x| read(&s, x, false)), [253, 255, 2, 7, 12]);
}

#[test]
fn rows_follow_the_same_rule_as_columns() {
    let up = displaced(0.0, 10.0, true, UndefinedAreas::Wrap);
    assert_eq!([0, 5, 12, 13].map(|y| read(&up, y, true)), [243, 248, 255, 0]);
    let down = displaced(255.0, 10.0, true, UndefinedAreas::Wrap);
    assert_eq!([240, 243, 245, 250, 255].map(|y| read(&down, y, true)), [253, 255, 2, 7, 12]);
}

/// Level 28 at 30 % moves by 30 px, which comes out a rounding error more: x 30 still reads the
/// first column, not the last.
#[test]
fn a_whole_pixel_shift_onto_the_first_column_reads_the_first() {
    let s = displaced(28.0, 30.0, false, UndefinedAreas::Wrap);
    assert_eq!([29, 30, 31].map(|x| read(&s, x, false)), [255, 0, 1]);
}

/// Half of a 16-bit map is no whole level: 32767 of 65535 shifts by 0.0002 px at 10 % and by 0.02 px at 999 %, 32768 by
/// as much the other way. Neither may bring the opposite edge into the first or the last column.
#[test]
fn a_neutral_16_bit_map_moves_nothing() {
    for (scale, level, vertical) in neutral_cases() {
        let s = displaced_by(AREA, SampleType::U8, [level / 65535.0; 2], false, scale, vertical, UndefinedAreas::Wrap);
        let columns = [0, 1, 128, 254, 255];
        assert_eq!(columns.map(|at| read(&s, at, vertical)), columns, "{scale} %, {level}, vertical {vertical}");
    }
}

/// On a 32-bit picture that shift shows. The first column still takes in nothing of the last, and the last keeps the trace
/// of its own neighbour: each reads what Repeat, which has no opposite edge, reads there.
#[test]
fn a_neutral_16_bit_map_reads_the_same_as_repeat() {
    for (scale, level, vertical) in neutral_cases() {
        let [wrap, repeat] = [UndefinedAreas::Wrap, UndefinedAreas::Repeat].map(|undefined| {
            let s = displaced_by(AREA, SampleType::F32, [level / 65535.0; 2], false, scale, vertical, undefined);
            (0..256).map(|at| if vertical { s.pixel(100, at) } else { s.pixel(at, 100) }).collect::<Vec<_>>()
        });
        assert_eq!(wrap, repeat, "{scale} %, {level}, vertical {vertical}");
    }
}

/// From 32768 px on, a position is rounded to steps of 1/256 px. That may not bring in the opposite edge either.
#[test]
fn a_neutral_16_bit_map_moves_nothing_far_from_the_canvas_origin() {
    const FAR: i32 = 32768;
    let area = Rect { x0: FAR, y0: FAR, x1: FAR + 256, y1: FAR + 256 };
    for (scale, level, vertical) in neutral_cases() {
        let s = displaced_by(area, SampleType::U8, [level / 65535.0; 2], false, scale, vertical, UndefinedAreas::Wrap);
        let columns = [0, 1, 128, 254, 255];
        let read = columns.map(|at| if vertical { s.pixel(FAR + 100, FAR + at)[1] } else { s.pixel(FAR + at, FAR + 100)[0] });
        assert_eq!(read.map(|v| (v * 255.0).round() as i32), columns, "{scale} %, {level}, vertical {vertical}");
    }
}

/// The two 16-bit levels next to half, on both axes, at a small, the full, a larger and the largest scale.
fn neutral_cases() -> Vec<(f32, f32, bool)> {
    let levels = [(32767.0, false), (32767.0, true), (32768.0, false), (32768.0, true)];
    [10.0, 100.0, 140.0, 999.0].into_iter().flat_map(|scale| levels.map(|(level, vertical)| (scale, level, vertical))).collect()
}

/// Repeat reads the edge column past the edge, and transparency fades over one pixel.
#[test]
fn the_other_undefined_areas_keep_their_edges() {
    let repeat = displaced(0.0, 10.0, false, UndefinedAreas::Repeat);
    assert_eq!([0, 12, 13, 20].map(|x| read(&repeat, x, false)), [0, 0, 0, 7]);
    let repeat = displaced(255.0, 10.0, false, UndefinedAreas::Repeat);
    assert_eq!([240, 243, 250].map(|x| read(&repeat, x, false)), [253, 255, 255]);
    let transparent = displaced(0.0, 10.0, false, UndefinedAreas::Transparent);
    let alpha = [11, 12, 13].map(|x| (transparent.pixel(x, 100)[3] * 255.0).round() as i32);
    assert_eq!(alpha, [0, 51, 255]);
}
