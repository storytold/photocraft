//! The coverage of a selection or mask surface, served to the framework tracer
//! (`craft::imaging::trace::outline`) and to `SelectionOverlay`: the one PhotoCraft mask adapter.

use craft::imaging::trace::{MaskRect, MaskSource, STEP_RANGE, bounded_step, quantised_region, trace_step};
use craft::ui::canvas::CanvasSpace;
use photocraft_raster::Surface;

/// A coverage mask over a PhotoCraft `Surface` (channel 0, 0 unselected to 1 selected).
pub(crate) struct SurfaceMask<'a> {
    surface: &'a Surface,
    revision: u64,
    size: [u32; 2],
    /// Side of the pixel blocks that each read as their centre pixel ([`Self::simplified`]); 1 reads every pixel.
    block: i32,
}

/// About the most outline segments marching ants draw. They are meshed again every frame, and a selection of scattered
/// pixels (a Magic Wand click in noise) has a segment for nearly each side of each pixel in view: over a million, which
/// took seconds a frame.
const MAX_ANT_SEGMENTS: usize = 1 << 15;

impl<'a> SurfaceMask<'a> {
    /// The mask `surface` of a document `size` pixels large. `revision` is the mask's own (its surface generation), not
    /// the document's, so an edit elsewhere in the document keeps the overlay's trace.
    pub(crate) fn new(surface: &'a Surface, revision: u64, size: [u32; 2]) -> Self {
        SurfaceMask { surface, revision, size, block: 1 }
    }

    /// This mask as `space` can show its marching ants, drawn `offset` from where it lies: read in blocks of pixels,
    /// just large enough for about [`MAX_ANT_SEGMENTS`], where its outline in view has more. `whole` when the overlay
    /// traces it outside the view too (it is mapped).
    pub(crate) fn simplified(self, ctx: &egui::Context, space: &CanvasSpace, offset: (i32, i32), whole: bool) -> Self {
        let step = trace_step(space.zoom_device(), 1);
        let (region, step) = if whole {
            (self.content_bounds(), bounded_step(self.content_bounds(), step))
        } else {
            let v = space.view.visible();
            let (dx, dy) = (f64::from(offset.0), f64::from(offset.1));
            let region = quantised_region([v.x0 - dx, v.y0 - dy, v.x1 - dx, v.y1 - dy], step, 1);
            (region.intersect(&self.content_bounds()), step)
        };
        // The same view of the same selection keeps its block: the ants move every frame.
        let key = (self.revision(), region, step);
        let id = egui::Id::unique(("marching ants block", space.view.rect.min.x.to_bits(), space.view.rect.min.y.to_bits()));
        let kept = ctx.data(|d| d.get_temp::<((u64, MaskRect, u32), i32)>(id)).filter(|(k, _)| *k == key);
        let block = kept.map_or_else(|| self.block_for(region, step), |(_, block)| block);
        ctx.data_mut(|d| d.insert_temp(id, (key, block)));
        SurfaceMask { block, ..self }
    }

    /// The block side that leaves the outline inside `region`, traced every `step` pixels, about
    /// [`MAX_ANT_SEGMENTS`]; 1 when it has no more as it is.
    fn block_for(&self, region: MaskRect, step: u32) -> i32 {
        let most = STEP_RANGE.1 * 4;
        let mut block = step.max(1);
        while block < most && self.segments_about(region, block) > MAX_ANT_SEGMENTS {
            block *= 2;
        }
        if block <= step { 1 } else { i32::try_from(block).unwrap_or(1) }
    }

    /// About how many segments the outline inside `region` has at `step`, from up to 64 of its rows: the vertical runs
    /// that start in each, and as many horizontal ones.
    fn segments_about(&self, region: MaskRect, step: u32) -> usize {
        let (columns, rows) = (region.width().div_ceil(step) as usize, region.height().div_ceil(step) as usize);
        let sampled = rows.min(64);
        let (mut above, mut row) = (vec![0.0f32; columns], vec![0.0f32; columns]);
        let mut starts = 0usize;
        for i in 0..sampled {
            let y = i32::try_from(i * rows / sampled * step as usize).unwrap_or(i32::MAX).saturating_add(region.y0);
            self.read_row(y.saturating_sub(step as i32), region.x0, step, &mut above);
            self.read_row(y, region.x0, step, &mut row);
            let edge = |r: &[f32]| (r[0] > 0.5) != (r[1] > 0.5);
            starts += row.windows(2).zip(above.windows(2)).filter(|(row, above)| edge(row) && !edge(above)).count();
        }
        (starts * 2).saturating_mul(rows).checked_div(sampled).unwrap_or(0)
    }
}

impl MaskSource for SurfaceMask<'_> {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The mask's revision with the scratch read-error generation: a selection tile that fails to read traces as
    /// empty, and as its pixels once it reads, without a new revision (`crate::scratch_reads`).
    fn revision(&self) -> u64 {
        // The block is part of what is read, so the overlay traces again when it changes.
        crate::scratch_reads::with(self.revision) ^ ((self.block as u64 - 1) << 48)
    }

    /// The allocated tiles: every pixel that differs from the default lies in one, and the union of their rects is
    /// cheap, where the exact bounds scan the pixels; the overlay asks every pass.
    fn content_bounds(&self) -> MaskRect {
        let r = self.surface.tile_bounds();
        if r.is_empty() { MaskRect::default() } else { MaskRect::new(r.x0, r.y0, r.x1, r.y1) }
    }

    fn read_row(&self, y: i32, x0: i32, step: u32, out: &mut [f32]) {
        let step = i32::try_from(step).unwrap_or(i32::MAX);
        let block = self.block;
        if block <= step {
            self.surface.sample_row_strided(y, x0, step, 0, out);
            return;
        }
        let centre = |v: i32| v.div_euclid(block).saturating_mul(block).saturating_add(block / 2);
        let mut values = vec![0.0f32; (out.len().saturating_mul(step as usize)) / block as usize + 2];
        self.surface.sample_row_strided(centre(y), centre(x0), block, 0, &mut values);
        let first = i64::from(x0.rem_euclid(block));
        for (i, out) in out.iter_mut().enumerate() {
            let at = (first + i as i64 * i64::from(step)) / i64::from(block);
            *out = values.get(at as usize).copied().unwrap_or(0.0);
        }
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        let mut value = [0.0];
        self.read_row(y, x, 1, &mut value);
        value[0]
    }
}

#[cfg(test)]
mod tests {
    use craft::imaging::trace::outline;
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    use serde_json::json;

    use super::*;
    use crate::PhotocraftApp;

    /// A `w` x `h` selection of about every second pixel, scattered.
    fn noise(w: i32, h: i32) -> Surface {
        let mut seed = 1u32;
        let bytes: Vec<u8> = (0..w * h)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                if seed & 0x100 == 0 { 0 } else { 255 }
            })
            .collect();
        Surface::from_interleaved(PixelFormat::GRAY8, Rect::new(0, 0, w, h), &bytes)
    }

    fn segments(mask: &SurfaceMask<'_>, step: u32) -> usize {
        outline(mask, mask.content_bounds(), step).len()
    }

    #[test]
    fn only_an_outline_too_dense_to_draw_is_simplified() {
        let scattered = noise(1024, 1024);
        let mask = SurfaceMask::new(&scattered, 1, [1024, 1024]);
        let all = segments(&mask, 1);
        assert!(all > 10 * MAX_ANT_SEGMENTS, "{all}");
        let block = mask.block_for(mask.content_bounds(), 1);
        let shown = segments(&SurfaceMask { block, ..mask }, 1);
        assert!((MAX_ANT_SEGMENTS / 8..MAX_ANT_SEGMENTS * 3 / 2).contains(&shown), "block {block}: {shown}");

        // Many edge pixels, but few and long segments: stripes keep their exact outline.
        let mut stripes = Surface::new(PixelFormat::GRAY8);
        for x in (0..1024).step_by(8) {
            stripes.fill_rect(Rect::new(x, 0, x + 3, 1024), &[1.0]);
        }
        let mask = SurfaceMask::new(&stripes, 1, [1024, 1024]);
        assert_eq!(mask.block_for(mask.content_bounds(), 1), 1);
    }

    #[test]
    fn a_scattered_selection_draws_a_bounded_number_of_ants() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        app.session
            .edit("scattered", |doc, _| {
                doc.selection = Some(noise(800, 600));
                Ok(())
            })
            .unwrap();
        app.sync_views();
        app.ui.views[0].zoom = 1.0;
        let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
                }
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(3);
        let shapes = h.output().shapes.clone();
        let quads: usize = h.ctx.tessellate(shapes, 1.0).iter().map(|p| triangles(&p.primitive) / 2).sum();
        assert!(quads > MAX_ANT_SEGMENTS / 8, "the ants are shown: {quads}");
        assert!(quads < MAX_ANT_SEGMENTS * 4, "{quads}");
    }

    fn triangles(primitive: &egui::epaint::Primitive) -> usize {
        match primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.indices.len() / 3,
            egui::epaint::Primitive::Callback(_) => 0,
        }
    }
}
