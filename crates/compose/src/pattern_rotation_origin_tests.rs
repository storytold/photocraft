//! #25836: unlinked 100% Pattern Fill quarter turns keep the first pixel at the origin.
//! The asymmetric test tile is generated here; the expected pixels are its own unrotated pixels
//! looked up by the inverse integer rotation, including the wrap across tile edges.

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

/// #26332: the three strings measured on the reference application. Along the axis that keeps the
/// tile's direction (row 0 at Angle 90) the render matches exactly. Along the reversed axis (column
/// 0 at Angle 90, row 0 at Angle -90) the measured strings hold the white pixel twice in 20 cells
/// (cells 0, 19 and 20) and lose one cell of the second quadrant, which no rotation of the tile grid
/// can give: a one-to-one quarter turn shows each tile pixel once per 20 cells. The render keeps the
/// one-to-one turn and differs from those two strings at exactly those two cells, 10 and 19.
#[test]
fn quarter_turns_match_the_measured_strings_except_the_reversed_axis_edge_cells() {
    assert_eq!(measured_line(90.0, false), "WRRRRRRRRRBBBBBBBBBBWR", "Angle 90, row 0");
    for (what, got, measured) in [
        ("Angle 90, column 0", measured_line(90.0, true), "WGGGGGGGGGRRRRRRRRRWWG"),
        ("Angle -90, row 0", measured_line(-90.0, false), "WBBBBBBBBBRRRRRRRRRWWB"),
    ] {
        assert_eq!(got.len(), measured.len(), "{what}: {got}");
        assert_eq!(got.matches('W').count(), 2, "{what}: one white pixel per 20 cells: {got}");
        let differing: Vec<usize> = got.chars().zip(measured.chars()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
        assert_eq!(differing, [10, 19], "{what}: rendered {got}, measured {measured}");
    }
}
