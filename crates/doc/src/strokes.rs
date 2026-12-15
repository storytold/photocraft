//! Stroke layers: brush strokes kept as editable paths instead of pixels. Pure data; the pixels are
//! drawn by `photocraft-paint` (`stroke_layer::render`) into [`StrokeLayer::cache`].
//!
//! Coordinates are document pixels (y down). Each stroke is a polyline of the points the brush
//! passed through; width and opacity are stored per point, so pen pressure stays editable.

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
    pub points: Vec<StrokePoint>,
    pub color: Color,
    /// Tip hardness `0..=1` (1 = hard edge).
    pub hardness: f32,
}

impl Default for VectorStroke {
    fn default() -> Self {
        VectorStroke { points: Vec::new(), color: Color::BLACK, hardness: 1.0 }
    }
}

impl VectorStroke {
    /// Bounds `(x0, y0, x1, y1)` of every dab, or `None` without points.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut out: Option<(f32, f32, f32, f32)> = None;
        for p in &self.points {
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
    pub strokes: Vec<VectorStroke>,
    /// Rendered appearance in document pixels, in the document's pixel format. Whoever changes
    /// `strokes` renders it again (`photocraft_vector::strokes::render_strokes`).
    pub cache: Surface,
}

impl StrokeLayer {
    /// An empty stroke layer whose pixels are stored in `format`.
    pub fn new(format: photocraft_color::PixelFormat) -> Self {
        StrokeLayer { strokes: Vec::new(), cache: Surface::new(format) }
    }

    /// Moves every stroke point by `(dx, dy)` px; the caller moves or re-renders [`Self::cache`].
    pub fn translate_strokes(&mut self, dx: f32, dy: f32) {
        for p in self.strokes.iter_mut().flat_map(|s| s.points.iter_mut()) {
            p.x += dx;
            p.y += dy;
        }
    }
}
