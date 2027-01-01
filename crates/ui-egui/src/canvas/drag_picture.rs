//! The CPU canvas while a drag changes much of a large document (a full-size layer moved, its opacity dragged): the
//! part of the document in view, composited at about the screen's size from reduced copies of the layers, instead of
//! every pixel of the document per step. The release shows the document itself again.

use std::sync::Arc;

use photocraft_doc::{DocId, Document, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::background_redraw::{preview_document_with, reduce};
use super::textures::{CanvasPicture, damage_since};
use crate::PhotocraftApp;

/// A step that redraws at least this many pixels is worth a picture of its own.
const COSTLY_PX: u64 = 4_000_000;

/// A drag shown at the screen's size, until its release.
pub(crate) struct DragPicture {
    doc: DocId,
    copies: Vec<ReducedCopy>,
    /// The scratch read-error generation the copies were made at: one made from an unreadable tile is not kept.
    reads: u64,
}

/// A layer's reduced pixels, kept while the drag leaves them as they are or only moves them.
struct ReducedCopy {
    /// The generation of the pixels and how far they were moved from it ([`Surface::shifted_from`]).
    from: (u64, i32, i32),
    k: u32,
    small: Surface,
    used: bool,
}

impl DragPicture {
    fn new(doc: DocId) -> Self {
        DragPicture { doc, copies: Vec::new(), reads: crate::scratch_reads::generation() }
    }

    fn reduced(&mut self, doc: &Document, k: u32) -> Document {
        let mut doc = doc.clone();
        // Not part of the picture.
        (doc.selection, doc.quick_mask) = (None, None);
        let reads = crate::scratch_reads::generation();
        if reads != self.reads {
            self.copies.clear();
            self.reads = reads;
        }
        self.copies.iter_mut().for_each(|c| c.used = false);
        let small = preview_document_with(&doc, k, &mut |s, k| self.copy(s, k, doc.size));
        // Another pane may show the document at another zoom, from copies of its own.
        self.copies.retain(|c| c.used || c.k != k);
        small
    }

    fn copy(&mut self, s: &Surface, k: u32, size: Size) -> Surface {
        let from = s.shifted_from();
        if let Some(c) = self.copies.iter_mut().find(|c| (c.from.0, c.k) == (from.0, k)) {
            c.used = true;
            // Whole reduced texels: a move that is no multiple of `k` leaves the copy up to half a texel off a fresh
            // reduction (the release draws the document itself).
            let step = |to: i32, at: i32| ((f64::from(to) - f64::from(at)) / f64::from(k)).round() as i32;
            return match (step(from.1, c.from.1), step(from.2, c.from.2)) {
                (0, 0) => c.small.clone(),
                (dx, dy) => photocraft_compose::proxy::translate_average(&c.small, s, k, size, dx, dy),
            };
        }
        let small = photocraft_compose::proxy::downsample_average(s, k, size);
        self.copies.push(ReducedCopy { from, k, small: small.clone(), used: true });
        small
    }
}

/// Ends the drag's picture once no button is held: the canvas shows the document itself.
pub(super) fn each_pass(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.drag_picture.is_some() && !ctx.input(|i| i.pointer.any_down()) {
        app.drag_picture = None;
        app.redraw_landed += 1;
    }
}

/// During a drag whose step since the canvas showed `seen` (revision, preview key) is costly: makes `p` the part of the
/// document a view shows (`zoom`, `visible`) and gives the pixels of `p.doc` that are this part. `None` leaves `p` alone.
pub(super) fn show_part(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    idx: usize,
    p: &mut CanvasPicture,
    seen: (u64, u64),
    (zoom, visible): (f32, Rect),
) -> Option<Rect> {
    let bounds = p.doc.bounds();
    // From 500 % the pixel grid reads the document's own pixels (the caller leaves the part out where the grid reads).
    let zoomed = !(zoom > 0.0 && zoom <= 5.0);
    if p.reduced || zoomed || ctx.viewport_id() != egui::ViewportId::ROOT || !ctx.input(|i| i.pointer.any_down()) {
        return None;
    }
    // A wide pixel (View › Pixel Aspect Ratio Correction) is `aspect` times as wide on screen: reduced by more than its
    // width in device pixels, the picture would lose horizontal detail.
    let across = zoom * app.ui.view.display_aspect().max(1.0);
    let k = (1.0 / across).floor().clamp(1.0, 64.0) as i32;
    let part = reduce(visible.intersect(&bounds), k);
    let area = Rect::new(part.x0 * k, part.y0 * k, part.x1 * k, part.y1 * k).intersect(&bounds);
    if area.is_empty() || (k > 1 && !photocraft_compose::proxy::average_faithful(&p.doc)) {
        return None;
    }
    if app.drag_picture.as_ref().is_none_or(|d| d.doc != p.id) {
        if seen == (p.revision, p.preview_key ^ p.display_key) || super::strokes::live_stroke(app, idx).is_some() {
            return None;
        }
        let changed = damage_since(app, idx, seen, (p.revision, p.preview_key), p.display_key, p.last_damage);
        let changed = changed.unwrap_or(bounds).intersect(&bounds).size().area();
        if changed < COSTLY_PX.max(2 * part.size().area()) {
            return None;
        }
        app.drag_picture = Some(DragPicture::new(p.id));
    }
    if k > 1 {
        p.doc = Arc::new(app.drag_picture.as_mut()?.reduced(&p.doc, k as u32));
    }
    (p.bounds, p.reduced) = (area, true);
    Some(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, SampleType};

    /// The kept copies serve the next step, also when another pane shows the document at another zoom in between, but
    /// not after a tile failed to read or read again: they may hold its placeholder zeros.
    #[test]
    fn copies_are_kept_for_each_zoom_until_a_scratch_read_error() {
        let doc = Document::with_background("d", Size::new(64, 64), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut drag = DragPicture::new(doc.id);
        let drawn = |drag: &mut DragPicture| drag.reduced(&doc, 4).layers[0].surface().unwrap().pixel(3, 3)[0];
        assert_eq!(drawn(&mut drag), 1.0);
        drag.copies[0].small.fill_rect(Rect::new(0, 0, 16, 16), &[0.0; 4]);
        drag.reduced(&doc, 8);
        assert_eq!(drawn(&mut drag), 0.0, "the kept copy is used");
        crate::scratch_reads::tests::simulate_read_error_transition();
        assert_eq!(drawn(&mut drag), 1.0, "made again from the layer");
    }
}
