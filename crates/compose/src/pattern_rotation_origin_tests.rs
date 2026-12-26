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
