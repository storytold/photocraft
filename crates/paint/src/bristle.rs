//! Brush tips made of single bristles (#28359).
//!
//! The tip is a computed print: one dot per bristle, placed by the shape. Dabs of the print at a small Spacing draw one
//! line per bristle, so the number, thickness and spread of the lines follow the tip's settings without a bitmap of its
//! own. What depends on the pen (how far a pointed brush spreads, how strongly the others mark) and the lag of soft
//! bristles behind the pointer is applied to each dab ([`crate::dynamics::DabBuilder`]).

use std::sync::{Mutex, PoisonError};

use photocraft_geom::Point;
use serde::{Deserialize, Serialize};

use crate::StrokePoint;
use crate::rng::rand01;
use crate::tile::GrayTile;

/// Largest diameter of a bristle tip, in pixels.
pub const MAX_BRISTLE_SIZE: f32 = 300.0;

/// How the bristles are arranged. The order is the one the `.abr` format numbers them in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum BristleShape {
    #[default]
    RoundPoint,
    RoundBlunt,
    RoundCurve,
    RoundAngle,
    RoundFan,
    FlatPoint,
    FlatBlunt,
    FlatCurve,
    FlatAngle,
    FlatFan,
}

impl BristleShape {
    pub const ALL: [Self; 10] = [
        Self::RoundPoint,
        Self::RoundBlunt,
        Self::RoundCurve,
        Self::RoundAngle,
        Self::RoundFan,
        Self::FlatPoint,
        Self::FlatBlunt,
        Self::FlatCurve,
        Self::FlatAngle,
        Self::FlatFan,
    ];

    /// The English name (a translation key).
    pub fn label(self) -> &'static str {
        match self {
            Self::RoundPoint => "Round Point",
            Self::RoundBlunt => "Round Blunt",
            Self::RoundCurve => "Round Curve",
            Self::RoundAngle => "Round Angle",
            Self::RoundFan => "Round Fan",
            Self::FlatPoint => "Flat Point",
            Self::FlatBlunt => "Flat Blunt",
            Self::FlatCurve => "Flat Curve",
            Self::FlatAngle => "Flat Angle",
            Self::FlatFan => "Flat Fan",
        }
    }

    fn is_flat(self) -> bool {
        matches!(self, Self::FlatPoint | Self::FlatBlunt | Self::FlatCurve | Self::FlatAngle | Self::FlatFan)
    }

    fn is_point(self) -> bool {
        matches!(self, Self::RoundPoint | Self::FlatPoint)
    }

    /// Half the thickness of the brush head, in brush radii: a flat brush is a quarter as thick as wide.
    pub(crate) fn depth(self) -> f32 {
        if self.is_flat() { 0.25 } else { 1.0 }
    }

    /// Half the width the bristles' places span across the stroke, in brush radii: a fan spreads past the Size.
    fn spread(self) -> f32 {
        if matches!(self, Self::RoundFan | Self::FlatFan) { 1.5 } else { 1.0 }
    }

    /// Half the side of the print, in brush radii: a fan spreads past the Size.
    fn reach(self) -> f32 {
        if matches!(self, Self::RoundFan | Self::FlatFan) { 1.75 } else { 1.25 }
    }

    /// Where bristle `i` of `n` touches, in brush radii: along the stroke and across it, for a stroke to the right at
    /// Angle 0. The bristles share the width evenly, each a little off its place.
    fn place(self, i: u32, n: u32) -> (f32, f32) {
        let r = |stream: u64| rand01(PLACE_SEED, u64::from(i), stream);
        let t = ((i as f32 + 0.5 + 0.6 * (r(0) - 0.5)) / n as f32) * 2.0 - 1.0;
        let j = r(1) * 2.0 - 1.0;
        let depth = self.depth();
        let chord = if self.is_flat() { 1.0 } else { (1.0 - t * t).max(0.0).sqrt() };
        match self {
            Self::RoundPoint | Self::FlatPoint => (0.5 * j * depth * chord, 0.5 * t),
            Self::RoundBlunt | Self::FlatBlunt => (j * depth * chord, t),
            Self::RoundCurve | Self::FlatCurve => (0.6 * j * depth * chord + 0.25 * t * t, t * (0.55 + 0.45 * t.abs())),
            Self::RoundAngle | Self::FlatAngle => (0.6 * j * depth * chord + 0.35 * t, t),
            Self::RoundFan => (0.35 * j + 0.3 * t * t - 0.15, 1.5 * t),
            Self::FlatFan => (0.1 * j + 0.3 * t * t - 0.15, 1.5 * t),
        }
    }
}

const PLACE_SEED: u64 = 0x6272_6973_746C_6531;
/// The pressure an input without a pen paints with: a mouse spreads a pointed brush less than a full press does.
const NO_PEN_PRESSURE: f32 = 0.8;
/// The thinnest bristle's radius in document pixels, so a hairline stays visible (and passes the Pencil's threshold).
const MIN_RADIUS_PX: f32 = 0.6;
/// Up to this Spacing the bristles draw lines rather than prints.
const LINE_SPACING: f32 = 0.05;
const PRINT_SIDES: (f32, f32) = (32.0, 512.0);
/// The least half side of a print as drawn, in document pixels: a pointed brush's print shrinks with the pressure, and
/// one smaller than this has no pixel centre within its texture (a pixel centre is half a pixel from a click at a whole
/// coordinate), so a light click or a horizontal stroke would leave no mark.
pub(crate) const MIN_PRINT_RADIUS: f32 = 0.75;

/// The bristles of a tip. Its Size, Angle and Spacing are the brush's own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct BristleTip {
    pub shape: BristleShape,
    /// Bristles, 0.01..1: how many there are.
    pub density: f32,
    /// 0.25..5: short bristles leave less paint, long ones trail further.
    pub length: f32,
    /// 0.01..2.
    pub thickness: f32,
    /// 0.01..1: soft bristles press flat and lag behind the pointer.
    pub stiffness: f32,
}

impl Default for BristleTip {
    fn default() -> Self {
        Self { shape: BristleShape::RoundPoint, density: 0.3, length: 1.0, thickness: 0.05, stiffness: 0.75 }
    }
}

impl BristleTip {
    pub const DENSITY: (f32, f32) = (0.01, 1.0);
    pub const LENGTH: (f32, f32) = (0.25, 5.0);
    pub const THICKNESS: (f32, f32) = (0.01, 2.0);
    pub const STIFFNESS: (f32, f32) = (0.01, 1.0);

    /// Every value at the closest one in its range; one that is no number takes the default.
    pub fn clamped(self) -> Self {
        let fit = |v: f32, (min, max): (f32, f32), default: f32| if v.is_nan() { default } else { v.clamp(min, max) };
        let d = Self::default();
        Self {
            shape: self.shape,
            density: fit(self.density, Self::DENSITY, d.density),
            length: fit(self.length, Self::LENGTH, d.length),
            thickness: fit(self.thickness, Self::THICKNESS, d.thickness),
            stiffness: fit(self.stiffness, Self::STIFFNESS, d.stiffness),
        }
    }

    /// The tip's print for a brush `size` pixels wide. Its side spans [`Self::reach`] brush sizes.
    pub fn print(self, size: f32) -> GrayTile {
        static PRINTS: Mutex<Vec<(BristleTip, u32, GrayTile)>> = Mutex::new(Vec::new());
        const KEPT: usize = 8;
        let tip = self.clamped();
        let size = if size.is_finite() { size.clamp(1.0, MAX_BRISTLE_SIZE) } else { 1.0 };
        let mut prints = PRINTS.lock().unwrap_or_else(PoisonError::into_inner);
        // The same tile object for the same tip, so its mip levels are kept as well.
        if let Some(i) = prints.iter().position(|(t, s, _)| *t == tip && *s == size.to_bits()) {
            let entry = prints.remove(i);
            let tile = entry.2.clone();
            prints.push(entry);
            return tile;
        }
        let tile = tip.draw(size);
        if prints.len() >= KEPT {
            prints.remove(0);
        }
        prints.push((tip, size.to_bits(), tile.clone()));
        tile
    }

    /// The radius of one bristle's dot, in document pixels, for a brush `size` pixels wide.
    fn dot_radius(self, size: f32) -> f32 {
        let brush_radius = size / 2.0;
        // The bristles of a pointed brush lie closer together and close the stroke.
        let min = if self.shape.is_point() { 1.4 * MIN_RADIUS_PX } else { MIN_RADIUS_PX };
        (0.06 * self.thickness * brush_radius).max(min) + 0.02 * (1.0 - self.stiffness).powi(2) * brush_radius
    }

    /// The step between dabs, for a `spacing` in brush sizes that gives `step` pixels: at a small Spacing each bristle
    /// draws a line, so the dots of a large, thin tip overlap. A pointed tip's print shrinks at a low pressure (a
    /// mouse's too, see [`Self::touch`]), and its dots with it: the step follows that scale as well.
    pub(crate) fn line_step(self, step: f64, size: f32, spacing: f32, p: &StrokePoint) -> f64 {
        if spacing > LINE_SPACING {
            return step;
        }
        let scale = self.touch(p).0.clamp(0.0, 1.0);
        step.min(f64::from(1.6 * self.clamped().dot_radius(size) * scale))
    }

    fn draw(self, size: f32) -> GrayTile {
        let reach = self.shape.reach();
        let side = (2.0 * size * reach).ceil().clamp(PRINT_SIDES.0, PRINT_SIDES.1);
        // Texels per brush radius, and per document pixel.
        let unit = side / (2.0 * reach);
        let texel = unit / (size / 2.0);
        let radius = self.dot_radius(size) * texel;
        let n = side as usize;
        let mut v = vec![0.0f32; n * n];
        let count = (self.density * 100.0).round().max(1.0) as u32;
        for i in 0..count {
            let (along, across) = self.shape.place(i, count);
            let (cx, cy) = (side / 2.0 + along * unit, side / 2.0 + across * unit);
            let span = |c: f32| ((c - radius - 1.0).max(0.0) as usize, ((c + radius + 1.0).max(0.0) as usize + 1).min(n));
            let ((x0, x1), (y0, y1)) = (span(cx), span(cy));
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                    if let Some(at) = v.get_mut(y * n + x) {
                        *at = at.max((radius + 0.5 - d).clamp(0.0, 1.0));
                    }
                }
            }
            // A dot under a texel across has no texel above the aliased threshold when it sits between texels: its own
            // texel is full, so every bristle leaves a mark.
            if cx >= 0.0 && cy >= 0.0 && (cx as usize) < n && (cy as usize) < n {
                v[cy as usize * n + cx as usize] = 1.0;
            }
        }
        GrayTile::from_fn(n as u32, n as u32, |x, y| v.get(y as usize * n + x as usize).copied().unwrap_or(0.0))
    }

    /// Half the width the bristles cover across the stroke, in brush radii: where the outermost bristle sits (a fan
    /// spreads wider than the Size) and its thickness.
    fn half_width(self, size: f32) -> f32 {
        let tip = self.clamped();
        let size = if size.is_finite() { size.clamp(1.0, MAX_BRISTLE_SIZE) } else { 1.0 };
        tip.shape.spread() + tip.dot_radius(size) / (size / 2.0)
    }

    /// Everything the bristles cover for a brush `size` pixels wide, as the corners of a convex ring of (along, across)
    /// points in brush radii, for a stroke to the right at Angle 0: the head (as wide as [`Self::half_width`], as deep as
    /// the shape) and every bristle's dot, which a flat or slanted shape places beyond the head's depth. The dots depend on
    /// the size, as a bristle has a width of at least a pixel.
    pub(crate) fn footprint(self, size: f32) -> Vec<[f32; 2]> {
        const HEAD_CORNERS: usize = 32;
        const DOT_CORNERS: usize = 12;
        let tip = self.clamped();
        let size = if size.is_finite() { size.clamp(1.0, MAX_BRISTLE_SIZE) } else { 1.0 };
        let corners = |at: [f32; 2], (rx, ry): (f32, f32), n: usize| {
            (0..n).map(move |k| {
                let t = std::f32::consts::TAU * k as f32 / n as f32;
                [at[0] + t.cos() * rx, at[1] + t.sin() * ry]
            })
        };
        let mut points: Vec<[f32; 2]> = corners([0.0, 0.0], (tip.shape.depth(), tip.half_width(size)), HEAD_CORNERS).collect();
        // A polygon of `DOT_CORNERS` corners that holds the dot's circle.
        let dot = tip.dot_radius(size) / (size / 2.0) / (std::f32::consts::PI / DOT_CORNERS as f32).cos();
        let count = (tip.density * 100.0).round().max(1.0) as u32;
        for i in 0..count {
            let (along, across) = tip.shape.place(i, count);
            points.extend(corners([along, across], (dot, dot), DOT_CORNERS));
        }
        convex_hull(points)
    }

    /// The print's half side in brush radii.
    pub(crate) fn reach(self) -> f32 {
        self.shape.reach()
    }

    /// How a dab at `p` marks: the factor of its size and of its strength. Pressure spreads a pointed brush and
    /// darkens the others; short bristles hold less paint.
    pub(crate) fn touch(self, p: &StrokePoint) -> (f32, f32) {
        let pressure = if p.pressure_present { p.pressure.clamp(0.0, 1.0) } else { NO_PEN_PRESSURE };
        let paint = self.length.clamp(Self::LENGTH.0, 1.0);
        if self.shape.is_point() { (0.15 + 0.85 * pressure, paint) } else { (1.0, paint * (0.25 + 0.75 * pressure)) }
    }

    /// How far the bristles trail behind the pointer, in brush radii.
    fn lag(self) -> f32 {
        (0.45 * (1.0 - self.stiffness) * self.length).clamp(0.0, 2.0)
    }

    /// Where the bristles touch once the pointer is at `pointer`: pulled along at most the lag behind it. `None` while
    /// the pointer moves and they stay where they are.
    pub(crate) fn drag(self, from: Option<Point>, pointer: Point, radius: f32) -> Option<Point> {
        let Some(from) = from else { return Some(pointer) };
        let (dx, dy) = (pointer.x - from.x, pointer.y - from.y);
        let away = dx.hypot(dy);
        let lag = f64::from(self.lag() * radius);
        if away == 0.0 {
            return Some(from);
        }
        if away <= lag {
            return None;
        }
        let k = (away - lag) / away;
        Some(Point::new(from.x + dx * k, from.y + dy * k))
    }
}

/// The corners of the convex hull of `points`, counter-clockwise; points that are no numbers are left out.
fn convex_hull(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.retain(|p| p[0].is_finite() && p[1].is_finite());
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let turn = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    // The lower chain, then the upper one back along the points.
    for pass in 0..2 {
        let start = hull.len();
        let walk: Vec<[f32; 2]> = if pass == 0 { points.clone() } else { points.iter().rev().copied().collect() };
        for p in walk {
            while hull.len() >= start + 2 && turn(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}
