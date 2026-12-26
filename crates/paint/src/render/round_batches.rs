//! Rasterize round dabs in tile order, keeping each coverage tile on one worker for a batch.
use super::{
    BrushContext, COV_TILE, CovTile, Dab, DabValues, Rect, RoundTip, SMALL_TIP_RADIUS, StrokeRenderer, TipProfile, admit, for_each_item, parallel, tile_key,
};
use rustc_hash::FxHashMap;

const BATCH_DABS: usize = 64;
// Bound each batch's tile assignments. A very wide individual tip already uses the workers.
const MAX_BATCH_RADIUS: f32 = 512.0;

struct RoundDab {
    rect: Rect,
    tip: RoundTip,
    opacity: f32,
}

impl RoundDab {
    fn new(ctx: &BrushContext, dab: &Dab, rect: Rect) -> Option<Self> {
        if dab.fine.is_some() {
            return None;
        }
        let ro = dab.roundness.max(0.5 / dab.radius).min(1.0);
        let rm = (dab.radius * ro).max(0.5);
        // Match the computed round path in rasterize_into. A tiny tip or transformed ellipse
        // needs the general rasterizer.
        if !(rm >= SMALL_TIP_RADIUS
            && dab.radius <= MAX_BATCH_RADIUS
            && dab.radius.is_finite()
            && dab.roundness.is_finite()
            && (dab.center.x as f32).is_finite()
            && (dab.center.y as f32).is_finite()
            && dab.angle.is_finite()
            && dab.alpha.is_finite()
            && (dab.angle == 0.0 || ro == 1.0)
            && dab.height_factor() == 1.0
            && (0.999..=1.0).contains(&dab.proj_scale))
        {
            return None;
        }
        // The same profile choice as the computed round path: a soft Eraser under Airbrush takes the measured falloff on 8-bit targets (#17663).
        let profile = if ctx.brush.erase && ctx.brush.build_up && ctx.u8_target {
            TipProfile::eraser_build_up(rm, ctx.brush.hardness)
        } else {
            TipProfile::new(rm, ctx.brush.hardness)
        };
        // The same geometric edge for hard ellipses as `rasterize_into`.
        let hard_ellipse = ctx.brush.hardness >= 1.0 && ro < 1.0;
        let tip = RoundTip { hard_ellipse, ..RoundTip::new(dab, rect, profile, false, rm, (dab.center.x as f32, dab.center.y as f32)) };
        Some(Self { rect, tip, opacity: dab.opacity })
    }

    fn pixels(&self) -> usize {
        rect_pixels(&self.rect)
    }
}

fn rect_pixels(rect: &Rect) -> usize {
    rect.width() as usize * rect.height() as usize
}

struct TileBatch<'a> {
    key: (i32, i32),
    dabs: Vec<&'a RoundDab>,
    coverage: Option<CovTile>,
    changed: bool,
}

impl TileBatch<'_> {
    fn rasterize(&mut self) {
        let (tx, ty) = self.key;
        let tile_rect = Rect::from_xywh(tx * COV_TILE, ty * COV_TILE, COV_TILE as u32, COV_TILE as u32);
        let mut scratch = [0.0; (COV_TILE * COV_TILE) as usize];
        for dab in &self.dabs {
            // A tile at the dab's ceiling already stays as it is: most of them inside a big hard brush.
            if self.coverage.as_ref().is_some_and(|tile| tile.cov.iter().all(|&c| c >= dab.opacity)) {
                continue;
            }
            let tr = tile_rect.intersect(&dab.rect);
            let (w, h) = (tr.width() as usize, tr.height() as usize);
            let vals = &mut scratch[..w * h];
            let tip = RoundTip { x0: tr.x0, y0: tr.y0, ..dab.tip };
            for (y, row) in vals.chunks_exact_mut(w).enumerate() {
                tip.row(y, row);
            }
            if vals.iter().any(|&v| v > 0.0) {
                let values = DabValues { vals, rect: tr, w, ceil: dab.opacity, color: None, depth: None, nc: 0 };
                self.changed |= values.tile(tr, self.key, self.coverage.get_or_insert_with(CovTile::new));
            }
        }
    }
}

impl StrokeRenderer {
    pub(super) fn raster_round_batches(&mut self, dabs: &[Dab]) -> bool {
        let brush = &self.ctx.brush;
        if brush.aliased
            || brush.wet_edges
            || self.per_dab_color
            || self.dual.is_some()
            || self.ctx.tip.is_some()
            || brush.noise
            || (brush.texture.enabled && brush.texture.each_tip && self.ctx.texture.is_some())
            || !brush.hardness.is_finite()
        {
            return false;
        }
        let mut candidates = Vec::with_capacity(BATCH_DABS);
        let mut round_dabs = Vec::with_capacity(BATCH_DABS);
        for batch in dabs.chunks(BATCH_DABS) {
            candidates.clear();
            round_dabs.clear();
            // Reject off-canvas dabs before allocating any coverage or tip data for them.
            candidates.extend(batch.iter().filter_map(|dab| {
                let rect = self.ctx.dab_rect(dab, false);
                (!rect.is_empty() && self.clip.is_none_or(|clip| !clip.intersect(&rect).is_empty())).then_some((dab, rect))
            }));
            // Too little work to split over tiles: paint the dabs one by one, without preparing tips.
            if parallel(candidates.iter().fold(0usize, |sum, (_, rect)| sum.saturating_add(rect_pixels(rect)))) {
                for &(dab, rect) in &candidates {
                    let Some(round) = RoundDab::new(&self.ctx, dab, rect) else { break };
                    round_dabs.push(round);
                }
            }
            if round_dabs.len() == candidates.len() {
                self.raster_round_batch(&round_dabs);
            } else {
                for &(dab, rect) in &candidates {
                    self.raster_primary_dab(dab, rect);
                }
            }
        }
        true
    }

    fn raster_round_batch(&mut self, batch: &[RoundDab]) {
        let mut by_tile = FxHashMap::<(i32, i32), Vec<&RoundDab>>::default();
        let mut pixels = 0;
        for dab in batch {
            let rect = dab.rect;
            if !admit(self.clip, &mut self.area_left, &mut self.refused, rect) {
                continue;
            }
            self.cov.bounds = self.cov.bounds.union(&rect);
            pixels += dab.pixels();
            for ty in rect.y0.div_euclid(COV_TILE)..=(rect.y1 - 1).div_euclid(COV_TILE) {
                for tx in rect.x0.div_euclid(COV_TILE)..=(rect.x1 - 1).div_euclid(COV_TILE) {
                    by_tile.entry((tx, ty)).or_default().push(dab);
                }
            }
        }
        // Each tile receives dabs in input order, including when batches reuse coverage from a
        // previous pass. The same mask, accumulation and damage rules apply as for a single dab.
        let mut tiles: Vec<_> =
            by_tile.into_iter().map(|(key, dabs)| TileBatch { key, dabs, coverage: self.cov.tiles.remove(&tile_key(key)), changed: false }).collect();
        for_each_item(&mut tiles, pixels, TileBatch::rasterize);
        for tile in tiles {
            if let Some(coverage) = tile.coverage {
                self.cov.tiles.insert(tile_key(tile.key), coverage);
            }
            if tile.changed {
                self.cov.dirty.insert(tile.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BrushSettings;
    use photocraft_geom::Point;

    #[test]
    fn overlapping_batches_and_individual_dabs_leave_identical_coverage() {
        for (hardness, roundness) in [(0.5, 1.0), (1.0, 1.0), (1.0, 0.5), (1.0, 0.3)] {
            let brush = BrushSettings { hardness, ..BrushSettings::default() };
            let clip = Rect::new(-20, -20, 100, 100);
            let mut serial = StrokeRenderer::new(&brush, None, 1.0).with_clip(clip);
            let mut batched = serial.clone();
            let mut dabs = Vec::new();
            for i in 0..(2 * BATCH_DABS + 8) {
                let x = ((i * 17) % 170) as f64 - 48.75;
                let y = ((i * 23) % 123) as f64 - 37.25;
                // Every seventh dab fills whole tiles, which later ones with a higher ceiling still lift.
                let radius = if i % 7 == 0 { 90.0 } else { 23.0 + (i % 9) as f32 };
                let mut dab = Dab::round(Point::new(x, y), radius, if i % 11 == 0 { 0.0 } else { 0.4 });
                dab.roundness = roundness;
                dab.opacity = if i % 3 == 0 { 0.6 } else { 0.9 };
                dabs.push(dab);
            }
            dabs[2].center = Point::new(2_000.0, 2_000.0);
            let prepared: Vec<_> = dabs.iter().map(|dab| RoundDab::new(&serial.ctx, dab, serial.ctx.dab_rect(dab, false)).unwrap()).collect();
            let total: usize = prepared.iter().filter(|dab| !clip.intersect(&dab.rect).is_empty()).map(RoundDab::pixels).sum();
            serial.area_left = (total * 4 / 5) as u64;
            batched.area_left = serial.area_left;
            for (dab, prepared_dab) in dabs.iter().zip(&prepared) {
                serial.raster_primary_dab(dab, prepared_dab.rect);
            }
            for batch in prepared.chunks(BATCH_DABS) {
                batched.raster_round_batch(batch);
            }

            assert!(serial.budget_exhausted() && batched.budget_exhausted());
            assert_eq!(batched.area_left, serial.area_left);
            assert_eq!(batched.cov.take_dirty(), serial.cov.take_dirty());
            let (bounds, expected) = serial.dense_coverage();
            let (actual_bounds, actual) = batched.dense_coverage();
            assert_eq!(actual_bounds, bounds);
            assert!(actual.iter().any(|&coverage| coverage > 0.0));
            assert!(actual.iter().map(|coverage| coverage.to_bits()).eq(expected.iter().map(|coverage| coverage.to_bits())));
        }
    }
}
