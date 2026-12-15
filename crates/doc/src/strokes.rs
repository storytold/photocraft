//! Stroke layers: brush strokes kept as editable paths instead of pixels. Pure data; the pixels are
//! drawn by `photocraft-paint` (`stroke_layer::render`) into [`StrokeLayer::cache`].
//!
//! Coordinates are document pixels (y down). Each stroke is a polyline of the points the brush
//! passed through; width and opacity are stored per point, so pen pressure stays editable.
//!
//! The strokes and each stroke's points are `Arc`-shared, so a document snapshot (undo, autosave,
//! background jobs) never copies them, and adding a stroke copies no earlier stroke's points
//! (`docs/architecture.md`, "Immutable snapshots").

use std::sync::Arc;

use photocraft_color::Color;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};

/// One point of a stroke: where the brush was, how wide its dab was and how opaque.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    /// Dab diameter in px at this point (brush size times the pressure-driven size).
    pub width: f32,
    /// Opacity `0..=1` at this point.
    pub opacity: f32,
}

/// One brush stroke on a stroke layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default)]
pub struct VectorStroke {
    /// Shared between snapshots; [`Arc::make_mut`] copies them only for an edit of this stroke.
    pub points: Arc<Vec<StrokePoint>>,
    pub color: Color,
    /// Tip hardness `0..=1` (1 = hard edge).
    pub hardness: f32,
    /// Where each further part of the stroke starts, as indices into `points` (increasing, each in
    /// `1..points.len()`); empty for a stroke of one part. One brush gesture's Symmetry copies are
    /// one stroke of several parts, so where they overlap they cover once, as a pixel stroke's do.
    /// Shared between snapshots as [`Self::points`] are.
    #[serde(skip_serializing_if = "no_parts")]
    pub parts: Arc<Vec<u32>>,
}

impl Default for VectorStroke {
    fn default() -> Self {
        VectorStroke { points: Arc::default(), color: Color::BLACK, hardness: 1.0, parts: Arc::default() }
    }
}

/// Whether a stroke has one part only (nothing to save in [`VectorStroke::parts`]).
fn no_parts(parts: &Arc<Vec<u32>>) -> bool {
    parts.is_empty()
}

impl VectorStroke {
    /// Whether [`Self::parts`] is in order and inside `points`.
    pub fn parts_valid(&self) -> bool {
        let mut prev = 0usize;
        self.parts.iter().all(|&i| {
            let i = i as usize;
            let ok = i > prev && i < self.points.len();
            prev = i;
            ok
        })
    }

    /// The stroke's parts: runs of points, each drawn as one polyline (all the points as one run
    /// when [`Self::parts`] is not valid).
    pub fn polylines(&self) -> Vec<&[StrokePoint]> {
        let pts = self.points.as_slice();
        if self.parts.is_empty() || !self.parts_valid() {
            return vec![pts];
        }
        let mut out = Vec::with_capacity(self.parts.len() + 1);
        let mut start = 0usize;
        for &end in self.parts.iter() {
            out.extend(pts.get(start..end as usize));
            start = end as usize;
        }
        out.extend(pts.get(start..));
        out
    }

    /// Bounds `(x0, y0, x1, y1)` of every dab, or `None` without points.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut out: Option<(f32, f32, f32, f32)> = None;
        for p in self.points.iter() {
            let r = (p.width.max(0.0) / 2.0) + 1.0;
            let b = (p.x - r, p.y - r, p.x + r, p.y + r);
            out = Some(match out {
                None => b,
                Some(o) => (o.0.min(b.0), o.1.min(b.1), o.2.max(b.2), o.3.max(b.3)),
            });
        }
        out
    }
}

/// A stroke layer: an ordered list of strokes (first = bottom) and their rendered pixels.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct StrokeLayer {
    /// Shared between snapshots; [`Arc::make_mut`] copies the list (not the points) for an edit.
    pub strokes: Arc<Vec<VectorStroke>>,
    /// Rendered appearance in document pixels, in the document's pixel format. Whoever changes
    /// `strokes` renders it again (`photocraft_vector::strokes::render_strokes`).
    pub cache: Surface,
}

impl StrokeLayer {
    /// An empty stroke layer whose pixels are stored in `format`.
    pub fn new(format: photocraft_color::PixelFormat) -> Self {
        StrokeLayer { strokes: Arc::default(), cache: Surface::new(format) }
    }

    /// Moves every stroke point by `(dx, dy)` px; the caller moves or re-renders [`Self::cache`].
    pub fn translate_strokes(&mut self, dx: f32, dy: f32) {
        for p in Arc::make_mut(&mut self.strokes).iter_mut().flat_map(|s| Arc::make_mut(&mut s.points).iter_mut()) {
            p.x += dx;
            p.y += dy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adding a stroke to a layer copies the stroke list but shares every earlier stroke's points
    /// and parts with the snapshot it came from (Undo keeps that snapshot).
    #[test]
    fn adding_a_stroke_shares_the_earlier_strokes_points_and_parts() {
        let p = StrokePoint { x: 0.0, y: 0.0, width: 1.0, opacity: 1.0 };
        let mirrored = VectorStroke { points: Arc::new(vec![p; 4]), parts: Arc::new(vec![2]), ..VectorStroke::default() };
        let mut layer = StrokeLayer { strokes: Arc::new(vec![mirrored]), ..StrokeLayer::new(photocraft_color::PixelFormat::RGBA8) };
        let snapshot = layer.clone();
        Arc::make_mut(&mut layer.strokes).push(VectorStroke::default());
        let (now, then) = (&layer.strokes[0], &snapshot.strokes[0]);
        assert!(Arc::ptr_eq(&now.points, &then.points) && Arc::ptr_eq(&now.parts, &then.parts));
    }
}
