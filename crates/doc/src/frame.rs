//! Image-placeholder geometry. The outline is normalized to the unit square; its affine
//! placement is independent of the image's placement, so resizing a frame never resamples it.
use crate::{Path, ShapeLayer, ShapeStroke};
use photocraft_geom::{Affine, Point, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct Frame {
    pub path: Path,
    pub transform: Affine,
    #[serde(default)]
    pub stroke: Option<ShapeStroke>,
}

impl Frame {
    pub fn outline(&self) -> Path {
        self.path.transform(&self.transform)
    }
    pub fn corners(&self) -> [Point; 4] {
        [Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(1.0, 1.0), Point::new(0.0, 1.0)].map(|p| self.transform.apply(p))
    }
    pub fn bounds(&self) -> Rect {
        let [a, b, c, d] = self.corners();
        let x0 = a.x.min(b.x).min(c.x).min(d.x);
        let y0 = a.y.min(b.y).min(c.y).min(d.y);
        let x1 = a.x.max(b.x).max(c.x).max(d.x);
        let y1 = a.y.max(b.y).max(c.y).max(d.y);
        // A quarter turn can leave an integer edge a few ulps outside the frame.
        // Remove that noise before rounding the bounds out to whole pixels.
        let snap = |v: f64| {
            let nearest = v.round();
            if (v - nearest).abs() < 1e-9 { nearest } else { v }
        };
        Rect::new(snap(x0).floor() as i32, snap(y0).floor() as i32, snap(x1).ceil() as i32, snap(y1).ceil() as i32)
    }
    /// Reject invalid metadata before it can enter geometry or rasterization.
    pub fn valid(&self) -> bool {
        self.transform.m.iter().all(|n| n.is_finite() && n.abs() <= 600_000.0)
            && self.transform.inverse().is_some()
            && {
                let [a, b, c, d, _, _] = self.transform.m;
                (0.01..=300_000.0).contains(&a.hypot(b)) && (0.01..=300_000.0).contains(&c.hypot(d))
            }
            && !self.path.is_empty()
            && self.path.subpaths.len() <= 4096
            && self.path.subpaths.iter().fold(0usize, |n, s| n.saturating_add(s.knots.len())) <= 100_000
            && self
                .path
                .subpaths
                .iter()
                .flat_map(|s| &s.knots)
                .flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl])
                .all(|p| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 10.0 && p.y.abs() <= 10.0)
            && self.corners().iter().all(|p| p.x.abs() <= 600_000.0 && p.y.abs() <= 600_000.0)
            && self.stroke.as_ref().is_none_or(|s| s.validate().is_ok() && (0.0..=1000.0).contains(&s.width) && s.opacity.is_finite())
    }
    pub fn stroke_shape(&self) -> Option<ShapeLayer> {
        let stroke = self.stroke.clone()?;
        Some(ShapeLayer {
            path: self.outline(),
            fill: None,
            stroke: Some(stroke),
            use_aligned_rendering: false,
            cache: None,
            psd_raw: None,
            live: None,
            density: 1.0,
            feather: 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Subpath;

    #[test]
    fn quarter_turn_does_not_add_a_column_to_the_frame() {
        let size = Affine { m: [400.0, 0.0, 0.0, 40.0, 0.0, 0.0] };
        let rotated = size.then(&Affine::rotate(std::f64::consts::FRAC_PI_2));
        let mut frame = Frame {
            path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]),
            transform: rotated.then(&Affine::translate(40.0, 0.0)),
            stroke: None,
        };
        assert_eq!(frame.bounds(), Rect::new(0, 0, 40, 400));

        // A real subpixel shift still covers both partially occupied columns.
        frame.transform = rotated.then(&Affine::translate(40.25, 0.0));
        assert_eq!(frame.bounds(), Rect::new(0, 0, 41, 400));
    }
}
