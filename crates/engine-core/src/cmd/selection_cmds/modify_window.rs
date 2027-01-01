//! The command's mask read, algorithm input/output and tiled replacement share this window.

use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;

pub(super) fn area(doc: &Document, radius: f32) -> Rect {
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
    let bounds = selection.content_bounds().intersect(&canvas);
    if bounds.is_empty() {
        return Rect::EMPTY;
    }
    let halo = (radius.ceil() as i32).saturating_add(1);
    bounds.inflate(halo).intersect(&canvas)
}

/// Expand's window with "Apply effect at canvas bounds" on (#26980): the selection's own extent
/// plus the expand's reach, past the canvas where the selection itself reaches past it, so the
/// expanded part outside the canvas is kept. `None` where Expand keeps [`area`]: a nonzero
/// default pixel (everything except some tiles), invalid tile coordinates, or a selection with
/// no selected pixel on the canvas.
pub(super) fn expand_area(doc: &Document, radius: f32) -> Option<Rect> {
    let canvas = doc.bounds();
    let selection = doc.selection.as_ref()?;
    if selection.default_pixel().first().is_some_and(|v| *v != 0.0) {
        return None;
    }
    let valid = (i32::MIN / TILE_SIZE)..=(i32::MAX / TILE_SIZE);
    if selection.tiles().any(|(tile, _)| !valid.contains(&tile.tx) || !valid.contains(&tile.ty)) {
        return None;
    }
    let content = selection.content_bounds();
    if content.intersect(&canvas).is_empty() || !has_canvas_pixel(selection, canvas) {
        return None;
    }
    // Every pixel outside the content is unselected, so the window's edge rows and columns are
    // empty and the expanded selection stays inside the window.
    let halo = (radius.ceil() as i32).saturating_add(1);
    Some(content.inflate(halo))
}

fn has_canvas_pixel(selection: &Surface, canvas: Rect) -> bool {
    let mut samples = Vec::new();
    for (coord, _) in selection.tiles() {
        let area = coord.rect().intersect(&canvas);
        if area.is_empty() {
            continue;
        }
        selection.read_region_into(area, &mut samples);
        if samples.iter().any(|&v| v > 0.0) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
