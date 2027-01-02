//! The command's mask read, algorithm input/output and tiled replacement share this window.

use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;

pub(super) fn area(doc: &Document, radius: f32) -> Rect {
    window(doc, radius, Edge::Canvas)
}

pub(super) fn feather_area(doc: &Document, reach: usize) -> Rect {
    window(doc, reach as f32, Edge::Feather)
}

/// Contract with Apply effect at canvas bounds follows an outline crossing the canvas
/// instead of treating the crossing itself as an edge (#26970).
pub(super) fn contract_area(doc: &Document, radius: f32) -> Rect {
    window(doc, radius, Edge::Contract)
}

enum Edge {
    Canvas,
    Feather,
    Contract,
}

fn window(doc: &Document, radius: f32, edge: Edge) -> Rect {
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
    let visible = bounds.intersect(&canvas);
    if visible.is_empty() {
        return Rect::EMPTY;
    }
    let halo = (radius.ceil() as i32).saturating_add(1);
    // An edge that crosses the canvas must blur from the real selection boundary.
    // Keep a zero rim so the kernel sees the same padding on every side.
    if matches!(edge, Edge::Feather) || (matches!(edge, Edge::Contract) && bounds != visible) {
        bounds.inflate(halo)
    } else {
        visible.inflate(halo).intersect(&canvas)
    }
}

/// An interior selection used to blur without padding. When the canvas is shorter
/// than the kernel, its length affects the Gaussian approximation. Keep those
/// exact samples on the canvas, while retaining the new falloff outside it.
pub(super) fn preserve_short_kernel(doc: &Document, area: Rect, reach: usize, radius: f32, out: &mut [f32]) {
    use photocraft_algo::selection as sel;

    let canvas = doc.bounds();
    if canvas.contains_rect(&area) || reach < canvas.width().min(canvas.height()) as usize {
        return;
    }
    let Some(selection) = doc.selection.as_ref() else { return };
    if !canvas.inflate(-1).contains_rect(&selection.content_bounds()) {
        return;
    }
    let inside = area.intersect(&canvas);
    let (w, h) = (inside.width() as usize, inside.height() as usize);
    let mask = sel::mask_from_surface(Some(selection), inside);
    let original = sel::feather(&mask, w, h, radius);
    let x = inside.x0.abs_diff(area.x0) as usize;
    let y = inside.y0.abs_diff(area.y0) as usize;
    for (dst, src) in out.chunks_exact_mut(area.width() as usize).skip(y).zip(original.chunks_exact(w)) {
        dst[x..x + w].copy_from_slice(src);
    }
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
