//! The command's mask read, algorithm input/output and tiled replacement share this window.

use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE};

pub(super) fn area(doc: &Document, radius: f32) -> Rect {
    window(doc, radius, false)
}

/// Contract with Apply effect at canvas bounds follows an outline crossing the canvas
/// instead of treating the crossing itself as an edge (#26970).
pub(super) fn contract_area(doc: &Document, radius: f32) -> Rect {
    window(doc, radius, true)
}

fn window(doc: &Document, radius: f32, follow_outline: bool) -> Rect {
    let canvas = doc.bounds();
    let Some(selection) = doc.selection.as_ref() else { return Rect::EMPTY };
    // content_bounds describes differences from the default. A nonzero default means
    // implicit selected pixels throughout the canvas, including with no allocated tiles.
    if selection.default_pixel().first().is_some_and(|v| *v != 0.0) {
        return canvas;
    }
    // Raw tile coordinates can come from document data. content_bounds sorts by i32
    // coordinate differences, which can overflow outside the pixel-addressable range.
    // The prior canvas reader only queries valid coordinates and safely ignores these.
    let valid = (i32::MIN / TILE_SIZE)..=(i32::MAX / TILE_SIZE);
    if selection.tiles().any(|(tile, _)| !valid.contains(&tile.tx) || !valid.contains(&tile.ty)) {
        return canvas;
    }
    let bounds = selection.content_bounds();
    let inside = bounds.intersect(&canvas);
    if inside.is_empty() {
        return Rect::EMPTY;
    }
    let halo = (radius.ceil() as i32).saturating_add(1);
    if follow_outline && bounds != inside {
        return bounds.inflate(halo);
    }
    inside.inflate(halo).intersect(&canvas)
}

#[cfg(test)]
mod tests;
