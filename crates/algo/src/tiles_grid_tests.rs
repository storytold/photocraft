//! Tiles: the grid with its lines (#32164), very small cells (#32165), how the tiles move (#32166) and layers with transparency (#32168).

use std::collections::{BTreeMap, BTreeSet};

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, TileFill, apply};

const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

fn params(count: u32, max_offset: f32, fill: TileFill, seed: u32) -> FilterParams {
    FilterParams::Tiles { count, max_offset, fill, foreground: BLUE, background: WHITE, seed }
}

/// Where Tiles takes each pixel of `canvas` from, `None` for the fill: the picture names each pixel's column and row in red and green.
fn sources(canvas: Rect, bounds: Rect, params: &FilterParams) -> BTreeMap<(i32, i32), Option<(i32, i32)>> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    let places = || (canvas.y0..canvas.y1).flat_map(|y| (canvas.x0..canvas.x1).map(move |x| (x, y)));
    let picture: Vec<f32> = places().flat_map(|(x, y)| [x as f32 / 255.0, y as f32 / 255.0, 0.0, 1.0]).collect();
    s.write_region(canvas, &picture);
    let out = apply(&s, params, bounds, bounds, None).read_region(canvas);
    let level = |v: f32| (v * 255.0).round() as i32;
    places().zip(out.as_chunks::<4>().0).map(|(at, px)| (at, (px[2] == 0.0).then(|| (level(px[0]), level(px[1]))))).collect()
}

fn canvas(width: i32, height: i32) -> Rect {
    Rect::new(0, 0, width, height)
}

/// At offset 1 no tile moves here, so the fill shows the grid alone.
#[test]
fn the_fill_between_the_tiles_has_the_measured_size() {
    for (width, height, count, fill) in [
        (256, 256, 10, 10311),
        (63, 60, 5, 1280),
        (71, 60, 5, 1260),
        // Cells of 6 px still hold tiles of 4 px; below that only the first tile is drawn.
        (256, 256, 40, 256 * 256 - 168 * 168),
        (256, 256, 45, 256 * 256 - 9),
        (256, 256, 50, 256 * 256 - 9),
        (256, 256, 60, 256 * 256 - 4),
        (256, 256, 85, 256 * 256 - 1),
        (256, 256, 99, 256 * 256),
        (100, 100, 20, 100 * 100 - 9),
        (100, 100, 25, 100 * 100 - 4),
        // More tiles than pixels.
        (20, 20, 99, 20 * 20),
    ] {
        let area = canvas(width, height);
        let found = sources(area, area, &params(count, 1.0, TileFill::Foreground, 7));
        assert!(found.iter().all(|(at, from)| from.is_none_or(|from| from == *at)), "{width} x {height}, {count} tiles: none moves");
        assert_eq!(found.values().filter(|from| from.is_none()).count(), fill, "{width} x {height}, {count} tiles");
    }
    // Ten tiles of 23 px with lines of 2 px, then a last one of 5 px.
    let area = canvas(256, 256);
    let found = sources(area, area, &params(10, 1.0, TileFill::Foreground, 7));
    let lines: Vec<i32> = (0..256).filter(|x| found[&(*x, 0)].is_none()).collect();
    assert_eq!(lines, (0..10).flat_map(|i| [i * 25 + 23, i * 25 + 24]).chain([255]).collect::<Vec<_>>());
    // A selection sets the corner of the grid and the size of its cells.
    let area = canvas(160, 160);
    let selection = Rect::new(30, 20, 130, 120);
    let found = sources(area, selection, &params(4, 1.0, TileFill::Foreground, 7));
    let lines: Vec<i32> = (0..160).filter(|x| found[&(*x, 20)].is_none()).collect();
    assert_eq!(lines, [53, 54, 78, 79, 103, 104, 128, 129]);
    assert!((0..160).all(|x| found[&(x, 19)] == Some((x, 19))), "nothing changes above the selection");
}

/// Every tile moves right and down by 0 to the cell size times the offset, and a later one covers an earlier one.
#[test]
fn tiles_move_right_and_down_by_whole_pixels() {
    for (count, max_offset, cell, last, limit) in [(10, 10.0, 25, 5, 2), (10, 50.0, 25, 5, 12), (10, 99.0, 25, 5, 24), (7, 30.0, 36, 0, 10)] {
        let area = canvas(256, 256);
        let mut seen = BTreeSet::new();
        for seed in 1..=3 {
            let found = sources(area, area, &params(count, max_offset, TileFill::Foreground, seed));
            assert_eq!(found, sources(area, area, &params(count, max_offset, TileFill::Foreground, seed)), "a seed repeats the picture");
            // Row by row, the shift of every tile that shows.
            let mut shifts = BTreeMap::new();
            for (at, from) in found.iter().filter_map(|(at, from)| Some((at, (*from)?))) {
                let shift = (at.0 - from.0, at.1 - from.1);
                assert_eq!(*shifts.entry((from.1 / cell, from.0 / cell)).or_insert(shift), shift, "a tile moves as a whole");
            }
            seen.extend(shifts.values().flat_map(|shift| [shift.0, shift.1]));
            let mut drawn: BTreeMap<_, _> = found.keys().map(|at| (*at, None)).collect();
            let length = |i: i32| if i < 256 / cell { cell - 2 } else { last };
            for ((row, column), shift) in shifts {
                for (v, u) in (0..length(row)).flat_map(|v| (0..length(column)).map(move |u| (v, u))) {
                    let from = (column * cell + u, row * cell + v);
                    if let Some(pixel) = drawn.get_mut(&(from.0 + shift.0, from.1 + shift.1)) {
                        *pixel = Some(from);
                    }
                }
            }
            assert!(drawn == found, "{count} tiles, offset {max_offset}: the tiles drawn row by row give the picture");
        }
        assert_eq!((seen.first(), seen.last()), (Some(&0), Some(&limit)), "{count} tiles, offset {max_offset}");
    }
}

#[test]
fn a_layer_keeps_its_outline_and_transparent_pixels_show_the_background_colour() {
    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    let (area, square) = (canvas(64, 64), Rect::new(8, 8, 48, 48));
    for (fill, colour) in [(TileFill::Background, WHITE), (TileFill::Foreground, BLUE), (TileFill::Inverse, [0.0, 1.0, 1.0, 1.0]), (TileFill::Unaltered, RED)] {
        for hidden in [[0.0; 4], [0.0, 1.0, 0.0, 0.0]] {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
            s.fill_rect(area, &hidden);
            s.fill_rect(square, &RED);
            let out = apply(&s, &params(4, 30.0, fill, 3), area, area, None);
            let mut seen = BTreeSet::new();
            for (x, y) in (0..64).flat_map(|y| (0..64).map(move |x| (x, y))) {
                let px = out.rgba(x, y);
                assert_eq!(px[3], s.rgba(x, y)[3], "{fill:?} ({x}, {y}): the alpha stays");
                if square.contains(x, y) {
                    assert!([RED, WHITE, colour].contains(&px), "{fill:?} ({x}, {y}): {px:?}");
                    seen.insert(px.map(|v| v as i32));
                }
            }
            assert!(seen.contains(&WHITE.map(|v| v as i32)), "{fill:?}: a tile brought transparent pixels along");
        }
    }
    // What a tile brings along from a half transparent place is laid over the background colour; a tile that stays changes nothing.
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(area, &[1.0, 0.0, 0.0, 0.5]);
    let soft = |max_offset| apply(&s, &params(4, max_offset, TileFill::Unaltered, 3), area, area, None);
    let mixed = soft(30.0);
    assert!((0..64).any(|x| mixed.rgba(x, 20) == [1.0, 0.5, 0.5, 0.5]));
    assert!(soft(1.0) == s, "no tile moves at 1 %");
}
