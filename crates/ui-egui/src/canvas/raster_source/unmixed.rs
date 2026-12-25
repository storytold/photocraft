//! The CPU canvas's composite as it was read before the checkerboard is mixed into it: other baked cells (another zoom,
//! other grid colours) mix into a copy of it instead of compositing the document again.

use egui::{Color32, ColorImage};
use photocraft_geom::Rect as DRect;

use super::{Picture, Shown};

/// How many reads are kept: the whole picture's and, of a document past the texture side, the latest detail ones.
const KEPT_READS: usize = 4;

/// One composite read: the texels of `area` at one per `factor` document pixels each way.
struct Kept {
    area: DRect,
    factor: u32,
    image: ColorImage,
    /// The part of `area` that changed since it was read; empty while every texel is current.
    stale: DRect,
}

/// The kept reads of one document's picture on one display.
#[derive(Default)]
pub(super) struct Unmixed {
    /// The picture the reads show (without a checkerboard) and the scratch read-error generation they were read at.
    of: Option<(Shown, u64)>,
    reads: Vec<Kept>,
    /// The pass that last read from them.
    pub(super) used: u64,
}

impl Unmixed {
    /// Brings the reads to `picture`: what changed since the picture they show is stale in them, and they go where
    /// that cannot be told.
    pub(super) fn follow(&mut self, picture: &Picture<'_>) {
        let now = (Shown { checker: None, ..picture.shown }, crate::scratch_reads::generation());
        if self.of == Some(now) {
            return;
        }
        let changed = self
            .of
            .filter(|(_, scratch)| *scratch == now.1)
            // The cells are no difference here: the reads hold none.
            .and_then(|(seen, _)| picture.damage(Shown { checker: picture.shown.checker, ..seen }));
        match changed {
            Some(r) => {
                let r = DRect::new(r.x0, r.y0, r.x1, r.y1);
                for read in &mut self.reads {
                    read.stale = read.stale.union(&r.intersect(&read.area));
                }
            }
            None => self.reads.clear(),
        }
        self.of = Some(now);
    }

    /// The document's picture that showed a preview counts as the committed document: the reads of it do too.
    pub(super) fn shown_as_document(&mut self, display_key: u64, was_preview: impl Fn(u64) -> bool) {
        if let Some((shown, _)) = &mut self.of
            && was_preview(shown.key ^ display_key)
        {
            shown.key = display_key;
        }
    }

    /// The current texels of `area` at `factor`, when one kept read holds them all.
    pub(super) fn copy(&self, area: DRect, factor: u32) -> Option<ColorImage> {
        // A tile that cannot be read shows a placeholder: compositing again is what gives it the chance to reload.
        if photocraft_raster::spill::any_failed() {
            return None;
        }
        let read = self.reads.iter().find(|read| read.factor == factor && on_grid(read.area, area, factor) && read.stale.intersect(&area).is_empty())?;
        let mut image = ColorImage::filled(texels(area, factor), Color32::TRANSPARENT);
        blit(&mut image, area, &read.image, read.area, area, factor).then_some(image)
    }

    /// Keeps `image`, just composited as `area` at `factor`: reads holding part of it take its texels, and it becomes
    /// a read of its own when none holds all of it.
    pub(super) fn keep(&mut self, area: DRect, factor: u32, image: &ColorImage) {
        // Texels composited while a tile is unreadable may be placeholders: they are not kept, and nothing is
        // served from reads kept before (see `copy`). A tile failing during the read moves the scratch generation,
        // which `follow` drops the reads at.
        if image.size != texels(area, factor) || photocraft_raster::spill::any_failed() {
            return;
        }
        for read in self.reads.iter_mut().filter(|read| read.factor == factor) {
            let overlap = read.area.intersect(&area);
            if !overlap.is_empty() && blit(&mut read.image, read.area, image, area, overlap, factor) && overlap.contains_rect(&read.stale) {
                read.stale = DRect::EMPTY;
            }
        }
        if self.reads.iter().any(|read| read.factor == factor && on_grid(read.area, area, factor)) {
            return;
        }
        self.reads.retain(|read| read.factor != factor || !on_grid(area, read.area, factor));
        self.reads.push(Kept { area, factor, image: image.clone(), stale: DRect::EMPTY });
        // The smallest go first: a pan's strips before the picture they border.
        while self.reads.len() > KEPT_READS {
            let Some(smallest) = (0..self.reads.len()).min_by_key(|&at| self.reads[at].image.pixels.len()) else { break };
            self.reads.remove(smallest);
        }
    }
}

/// The size in texels of `area` at one texel per `factor` pixels, rounded up.
fn texels(area: DRect, factor: u32) -> [usize; 2] {
    let factor = factor.max(1);
    [area.width().div_ceil(factor) as usize, area.height().div_ceil(factor) as usize]
}

/// Whether the texels of `inner` are texels of `outer`: it lies inside, starts on `outer`'s grid and ends on it or
/// with `outer`.
fn on_grid(outer: DRect, inner: DRect, factor: u32) -> bool {
    let factor = factor.max(1);
    let starts = |at: i32, origin: i32| at.abs_diff(origin).is_multiple_of(factor);
    outer.contains_rect(&inner)
        && starts(inner.x0, outer.x0)
        && starts(inner.y0, outer.y0)
        && (inner.x1 == outer.x1 || starts(inner.x1, outer.x0))
        && (inner.y1 == outer.y1 || starts(inner.y1, outer.y0))
}

/// Copies the texels of `part` from `src`, which holds `src_area`, into `dst`, which holds `dst_area`. False, with
/// `dst` unchanged, when `part` is not on both grids.
fn blit(dst: &mut ColorImage, dst_area: DRect, src: &ColorImage, src_area: DRect, part: DRect, factor: u32) -> bool {
    if part.is_empty() || !on_grid(dst_area, part, factor) || !on_grid(src_area, part, factor) {
        return false;
    }
    let factor = factor.max(1);
    let [width, height] = texels(part, factor);
    let at = |area: DRect| [(part.x0.abs_diff(area.x0) / factor) as usize, (part.y0.abs_diff(area.y0) / factor) as usize];
    let ([dx, dy], [sx, sy]) = (at(dst_area), at(src_area));
    let (dst_width, src_width) = (dst.size[0], src.size[0]);
    for row in 0..height {
        let (to, from) = ((dy + row) * dst_width + dx, (sy + row) * src_width + sx);
        let (Some(to), Some(from)) = (dst.pixels.get_mut(to..to + width), src.pixels.get(from..from + width)) else { return false };
        to.copy_from_slice(from);
    }
    true
}
