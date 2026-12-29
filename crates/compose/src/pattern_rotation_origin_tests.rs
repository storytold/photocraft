//! #25836: unlinked 100% Pattern Fill quarter turns keep the first pixel at the origin.
//! The asymmetric test tile is generated here; the expected pixels are its own unrotated pixels
//! looked up by the inverse integer rotation, including the wrap across tile edges. Tiles with a
//! side of even length follow the measured order of #26332 instead.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Fill, Layer, LayerContent, Pattern};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;

const TILE_WIDTH: i32 = 5;
const TILE_HEIGHT: i32 = 3;

fn pattern() -> Pattern {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    for y in 0..TILE_HEIGHT {
        for x in 0..TILE_WIDTH {
            surface.write_pixel(x, y, &[x as f32 / TILE_WIDTH as f32, y as f32 / TILE_HEIGHT as f32, 0.5, 1.0]);
        }
    }
    Pattern::new("Rotation test tile", surface, TILE_WIDTH as u32, TILE_HEIGHT as u32)
}

fn document(pattern: Pattern, angle: f32, link: bool, phase: (f32, f32), scale: f32) -> Document {
    let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale, angle, link, phase };
    let mut doc = Document::new("Pattern Fill", Size::new(22, 22), ColorMode::Rgb, SampleType::U8);
    doc.patterns.push(pattern);
    doc.layers.push(Layer::new("Pattern Fill", LayerContent::Fill(fill)));
    doc
}

#[test]
fn quarter_turns_rotate_the_pixel_grid_about_the_first_pixel() {
    let tile = pattern();
    let rect = Rect::new(0, 0, 22, 22);
    let straight = crate::render(&document(tile.clone(), 0.0, false, (0.0, 0.0), 1.0), rect);
    for angle in [90.0, -90.0] {
        let turned = crate::render(&document(tile.clone(), angle, false, (0.0, 0.0), 1.0), rect);
        for y in 0..rect.height() as i32 {
            for x in 0..rect.width() as i32 {
                let (u, v) = if angle > 0.0 { (-y, x) } else { (y, -x) };
                let source = (v.rem_euclid(TILE_HEIGHT) * rect.width() as i32 + u.rem_euclid(TILE_WIDTH)) as usize;
                let target = (y * rect.width() as i32 + x) as usize;
                assert!(turned.px[target].iter().zip(straight.px[source]).all(|(a, b)| (a - b).abs() < 1e-5), "{angle} degrees at ({x}, {y})");
            }
        }
    }
}

#[test]
fn other_fill_placements_keep_the_existing_sampling() {
    use crate::pattern::{Placement, Tile, render};
    let tile = Tile::new(&pattern()).unwrap();
    let frame = Rect::new(4, 7, 22, 22);
    let rect = Rect::new(0, 0, 22, 22);
    for (link, phase, scale, angle) in [
        (false, (0.0, 0.0), 1.0, 0.0),
        (false, (2.0, 1.0), 2.0, 0.0),
        (true, (0.0, 0.0), 1.0, 90.0),
        (false, (1.0, 0.0), 1.0, -90.0),
        (false, (0.0, 0.0), 0.5, 90.0),
        (false, (0.0, 0.0), 1.0, 45.0),
        (false, (0.0, 0.0), 1.0, 180.0),
    ] {
        let prior = Placement::new(frame, link, phase, scale, angle);
        let fill = Placement::fill(frame, link, phase, scale, angle);
        assert_eq!(render(&tile, &fill, rect), render(&tile, &prior, rect), "link={link} phase={phase:?} scale={scale} angle={angle}");
    }
}

/// #26332: the reference application's test tile, 20 x 20: red, green, blue and black quadrants
/// (top left, top right, bottom left, bottom right), with one white pixel at (0, 0).
fn quadrant_pattern() -> Pattern {
    const SIDE: i32 = 20;
    let mut surface = Surface::new(PixelFormat::RGBA8);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let px = match (x < SIDE / 2, y < SIDE / 2) {
                _ if (x, y) == (0, 0) => [1.0, 1.0, 1.0, 1.0],
                (true, true) => [1.0, 0.0, 0.0, 1.0],
                (false, true) => [0.0, 1.0, 0.0, 1.0],
                (true, false) => [0.0, 0.0, 1.0, 1.0],
                (false, false) => [0.0, 0.0, 0.0, 1.0],
            };
            surface.write_pixel(x, y, &px);
        }
    }
    Pattern::new("Quadrant test tile", surface, SIDE as u32, SIDE as u32)
}

/// The letter of the test tile's colour a rendered pixel shows: W, R, G, B or K.
fn letter(px: [f32; 4]) -> char {
    match (px[0] > 0.5, px[1] > 0.5, px[2] > 0.5) {
        (true, true, true) => 'W',
        (true, false, false) => 'R',
        (false, true, false) => 'G',
        (false, false, true) => 'B',
        (false, false, false) => 'K',
        _ => '?',
    }
}

/// The 22 pixels of row 0 or column 0 of an unlinked 100 % Pattern Fill of the quadrant tile at
/// `angle`, on a 400 x 300 px RGB 8-bit document as measured.
fn measured_line(angle: f32, column: bool) -> String {
    let tile = quadrant_pattern();
    let fill = Fill::Pattern { name: tile.name.clone(), id: tile.id.clone(), scale: 1.0, angle, link: false, phase: (0.0, 0.0) };
    let mut doc = Document::new("Pattern Fill", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    doc.patterns.push(tile);
    doc.layers.push(Layer::new("Pattern Fill", LayerContent::Fill(fill)));
    let rect = if column { Rect::new(0, 0, 1, 22) } else { Rect::new(0, 0, 22, 1) };
    crate::render(&doc, rect).px.iter().map(|px| letter(*px)).collect()
}

/// #26332: the three strings measured on the reference application. Row 0 at Angle 90 keeps the
/// tile's direction. Column 0 at Angle 90 and row 0 at Angle -90 read the tile backwards, and there
/// each 20 px period holds the white pixel at both ends (cells 0, 19 and 20) and one cell less of
/// a quadrant. Which texel is left out does not show in this tile: see
/// `quarter_turns_read_each_texel_as_measured`.
#[test]
fn quarter_turns_match_the_measured_strings() {
    assert_eq!(measured_line(90.0, false), "WRRRRRRRRRBBBBBBBBBBWR", "Angle 90, row 0");
    assert_eq!(measured_line(90.0, true), "WGGGGGGGGGRRRRRRRRRWWG", "Angle 90, column 0");
    assert_eq!(measured_line(-90.0, false), "WBBBBBBBBBRRRRRRRRRWWB", "Angle -90, row 0");
}

/// A `w` x `h` tile with a colour of its own in every texel.
fn distinct_pattern(w: i32, h: i32) -> Pattern {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    for y in 0..h {
        for x in 0..w {
            surface.write_pixel(x, y, &[(x + 1) as f32 / 32.0, (y + 1) as f32 / 32.0, 0.5, 1.0]);
        }
    }
    Pattern::new("Distinct texel tile", surface, w as u32, h as u32)
}

/// #26332: which tile texel each document cell shows, measured on the reference application with
/// a distinct colour per texel. Per case: tile size, angle, the tile columns that document rows
/// 0, 1, 2, ... show and the tile rows that document columns 0, 1, 2, ... show. An axis of even
/// length leaves out its last texel and shows its first one twice when it is the one the turn
/// reads backwards and the other side is even, or the forward one and the other side is odd.
/// Everything else is the plain rotation.
#[test]
fn quarter_turns_read_each_texel_as_measured() {
    type Case = ((i32, i32), f32, [usize; 10], [usize; 10]);
    let cases: [Case; 7] = [
        ((8, 6), 90.0, [0, 6, 5, 4, 3, 2, 1, 0, 0, 6], [0, 1, 2, 3, 4, 5, 0, 1, 2, 3]),
        ((8, 6), -90.0, [0, 1, 2, 3, 4, 5, 6, 7, 0, 1], [0, 4, 3, 2, 1, 0, 0, 4, 3, 2]),
        ((8, 8), 90.0, [0, 6, 5, 4, 3, 2, 1, 0, 0, 6], [0, 1, 2, 3, 4, 5, 6, 7, 0, 1]),
        ((8, 5), 90.0, [0, 7, 6, 5, 4, 3, 2, 1, 0, 7], [0, 1, 2, 3, 4, 0, 1, 2, 3, 4]),
        ((8, 5), -90.0, [0, 0, 1, 2, 3, 4, 5, 6, 0, 0], [0, 4, 3, 2, 1, 0, 4, 3, 2, 1]),
        ((7, 6), 90.0, [0, 6, 5, 4, 3, 2, 1, 0, 6, 5], [0, 0, 1, 2, 3, 4, 0, 0, 1, 2]),
        ((7, 5), 90.0, [0, 6, 5, 4, 3, 2, 1, 0, 6, 5], [0, 1, 2, 3, 4, 0, 1, 2, 3, 4]),
    ];
    let rect = Rect::new(0, 0, 10, 10);
    for ((w, h), angle, columns, rows) in cases {
        let tile = distinct_pattern(w, h);
        let straight = crate::render(&document(tile.clone(), 0.0, false, (0.0, 0.0), 1.0), rect);
        let turned = crate::render(&document(tile, angle, false, (0.0, 0.0), 1.0), rect);
        for y in 0..10 {
            for x in 0..10 {
                let (u, v) = (columns[y], rows[x]);
                let (got, want) = (turned.px[y * 10 + x], straight.px[v * 10 + u]);
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{w} x {h} at {angle} degrees: ({x}, {y}) must show texel ({u}, {v})");
            }
        }
    }
}
