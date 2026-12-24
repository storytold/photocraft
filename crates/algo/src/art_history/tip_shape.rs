//! The shape of the tip a generated stroke's dabs are painted with (#31944). It keeps its angle
//! along the stroke; a dab's own angle does not turn it.

use super::{Dab, coverage_at, dab_bounds, floor_i32};

/// The shape of a brush tip.
pub enum TipShape {
    /// A computed tip: a circle, or an ellipse squeezed across its long axis.
    Computed(Ellipse),
    /// A picture tip.
    Picture(Picture),
}

/// A computed tip that is not round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    roundness: f32,
    sin: f32,
    cos: f32,
}

/// One drawing of a picture tip, its flips, angle and roundness applied: `width` coverage values
/// a row, with the tip's centre on the corner between pixels at `centre`.
pub struct TipMask {
    pub radius: f32,
    pub centre: [f32; 2],
    pub width: usize,
    pub data: Vec<f32>,
}

/// A picture tip's drawings, the largest first: a dab reads the one nearest above its own size.
pub struct Picture(Vec<TipMask>);

impl TipMask {
    fn height(&self) -> usize {
        self.data.len().checked_div(self.width).unwrap_or(0)
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { return 0.0 };
        if x >= self.width {
            return 0.0;
        }
        y.checked_mul(self.width).and_then(|i| self.data.get(i.checked_add(x)?)).copied().unwrap_or(0.0)
    }

    /// The coverage `(dx, dy)` from the tip's centre, in the drawing's pixels.
    fn sample(&self, dx: f32, dy: f32) -> f32 {
        let (x, y) = (self.centre[0] + dx - 0.5, self.centre[1] + dy - 0.5);
        if !(x.is_finite() && y.is_finite()) {
            return 0.0;
        }
        let (x0, y0) = (floor_i32(x), floor_i32(y));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (x1, y1) = (x0.saturating_add(1), y0.saturating_add(1));
        let top = self.at(x0, y0) * (1.0 - fx) + self.at(x1, y0) * fx;
        let bottom = self.at(x0, y1) * (1.0 - fx) + self.at(x1, y1) * fx;
        top * (1.0 - fy) + bottom * fy
    }
}

impl TipShape {
    /// A computed tip of `roundness` (1 is a circle) with its long axis turned by `angle` degrees
    /// counter-clockwise.
    pub fn computed(roundness: f32, angle: f32) -> Self {
        let roundness = if roundness.is_finite() { roundness.clamp(0.01, 1.0) } else { 1.0 };
        let angle = if angle.is_finite() { angle.to_radians() } else { 0.0 };
        Self::Computed(Ellipse { roundness, sin: angle.sin(), cos: angle.cos() })
    }

    /// A picture tip from its drawings, the largest first; `None` when there is none to read.
    pub fn picture(masks: Vec<TipMask>) -> Option<Self> {
        let ok = |m: &TipMask| m.radius.is_finite() && m.radius > 0.0 && m.width > 0 && !m.data.is_empty();
        (!masks.is_empty() && masks.iter().all(ok)).then_some(Self::Picture(Picture(masks)))
    }

    /// Bounding rectangle of `dab` in document pixels: a picture's corners reach past the radius.
    pub fn bounds(&self, dab: &Dab) -> Option<(i32, i32, i32, i32)> {
        let Self::Picture(picture) = self else { return dab_bounds(dab) };
        let Some((mask, scale)) = picture.for_dab(dab) else { return dab_bounds(dab) };
        let [cx, cy] = mask.centre;
        let reach = cx.max(mask.width as f32 - cx).max(cy).max(mask.height() as f32 - cy) * scale;
        dab_bounds(&Dab { radius: reach.max(dab.radius), ..*dab })
    }

    /// How much `dab` covers the pixel `(x, y)`; `hardness` is that of a computed tip.
    pub(super) fn coverage(&self, dab: &Dab, x: i32, y: i32, hardness: f32) -> f32 {
        match self {
            Self::Computed(e) if e.roundness < 1.0 => e.coverage(dab, x, y, hardness),
            Self::Computed(_) => coverage_at(dab, x, y, hardness),
            Self::Picture(picture) => {
                let Some((mask, scale)) = picture.for_dab(dab) else { return 0.0 };
                mask.sample((x as f32 + 0.5 - dab.x) / scale, (y as f32 + 0.5 - dab.y) / scale)
            }
        }
    }
}

impl Picture {
    /// The drawing `dab` reads and the document pixels one of its pixels takes, `None` for a dab
    /// pressed down to nothing.
    fn for_dab(&self, dab: &Dab) -> Option<(&TipMask, f32)> {
        if !(dab.radius.is_finite() && dab.radius > 0.0) {
            return None;
        }
        let mask = self.0.iter().rev().find(|m| m.radius >= dab.radius).or_else(|| self.0.first())?;
        Some((mask, dab.radius / mask.radius))
    }
}

impl Ellipse {
    /// [`coverage_at`] on the squeezed tip: the same soft profile between centre and rim, and a rim
    /// one pixel wide all around.
    fn coverage(self, dab: &Dab, x: i32, y: i32, hardness: f32) -> f32 {
        let (dx, dy) = (x as f32 + 0.5 - dab.x, y as f32 + 0.5 - dab.y);
        let r = dab.radius;
        if !(dx.is_finite() && dy.is_finite() && r > 0.0) || dx.hypot(dy) >= r + 0.5 {
            return 0.0;
        }
        // The short axis stays at least a pixel wide.
        let short = (r * self.roundness).max(0.5).min(r);
        // Along and across the long axis; the document's y runs down.
        let (u, v) = (dx * self.cos - dy * self.sin, dx * self.sin + dy * self.cos);
        // 0 at the centre, 1 on the rim.
        let q = (u / r).hypot(v / short);
        if q <= 0.0 {
            return 1.0;
        }
        // How fast `q` grows per pixel here turns it into a distance from the rim.
        let slope = (u / (r * r)).hypot(v / (short * short)) / q;
        let edge = (0.5 - (q - 1.0) / slope).clamp(0.0, 1.0);
        let inner = hardness.clamp(0.0, 1.0);
        let falloff = if q <= inner || (1.0 - inner) * r < 1.0e-3 {
            1.0
        } else {
            let t = ((q - inner) / (1.0 - inner)).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        edge * falloff
    }
}
