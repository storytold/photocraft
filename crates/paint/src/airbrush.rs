//! Spray-can brush tips (#28361).
//!
//! The pen's pressure is the can's distance from the paper: more pressure, narrower spray. Leaning the pen stretches the
//! spray along the lean, and Distortion opens it into a cone on the side the pen points to. [`Spray::new`] works the shape
//! out for each dab; [`SprayTip`] gives its coverage, broken into grains and blobs by the tip's other settings.

use photocraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::rng::{hash2, rand01, stream};
use crate::{Dab, StrokePoint, TipProfile};

/// Smallest diameter of an airbrush tip, in pixels.
pub const MIN_AIRBRUSH_SIZE: f32 = 1.0;
/// Largest diameter of an airbrush tip, in pixels.
pub const MAX_AIRBRUSH_SIZE: f32 = 300.0;

/// The distance an input without a pen sprays from: 18 px at Size 60 (measured).
const NO_PEN_DISTANCE: f32 = 16.0 / 60.0;
/// The narrowest spray, at full pressure, in pixels. Overlapping dabs close their soft edges, so a stroke comes out 1 to
/// 2 px wider than its dabs.
const NOZZLE_PX: f32 = 2.5;
/// How the spray lengthens with the lean: `cos(lean) ^ -STRETCH`, fitted to 39 px at 40 degrees and 56 px at 60 (32 px upright).
const STRETCH: f32 = 0.78;
/// A flatter pen sprays as at this lean, in degrees.
const MAX_LEAN: f32 = 80.0;
/// The cone at 100 % Distortion and `CONE_LEAN` degrees, in brush sizes: its length and half its widest width (measured).
const CONE: (f32, f32) = (3.95, 1.83);
const CONE_LEAN: f32 = 60.0;
/// The softness of the cone's sides and of its far end, as shares of its half width and length.
const CONE_BLUR: (f32, f32) = (0.06, 0.12);
/// From this Spatter Size on the spray is blobs alone.
const ALL_BLOBS: f32 = 0.25;
const GRAIN_PX: f32 = 1.5;
const GRAIN_SALT: u64 = 0x0067_7261_696E;
const MAX_BLOBS: usize = 3;
/// Below this radius a pixel takes the average of samples inside it.
const SMALL_RADIUS: f32 = 3.0;
const SUBPIXEL: [f32; 4] = [-0.375, -0.125, 0.125, 0.375];

/// The spray of an airbrush tip. Its Size, Hardness and Spacing are the brush's own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct AirbrushTip {
    /// 0..1: how far a leaning pen opens the spray into a cone.
    pub distortion: f32,
    /// 0..1: how much the spray breaks into grains.
    pub granularity: f32,
    /// 0.01..1: the size of the blobs in the spray.
    pub spatter_size: f32,
    /// 1..200: how many blobs there are.
    pub spatter_amount: f32,
}

impl Default for AirbrushTip {
    fn default() -> Self {
        Self { distortion: 0.0, granularity: 0.0, spatter_size: 0.01, spatter_amount: 200.0 }
    }
}

impl AirbrushTip {
    pub const HARDNESS: (f32, f32) = (0.01, 1.0);
    pub const DISTORTION: (f32, f32) = (0.0, 1.0);
    pub const GRANULARITY: (f32, f32) = (0.0, 1.0);
    pub const SPATTER_SIZE: (f32, f32) = (0.01, 1.0);
    pub const SPATTER_AMOUNT: (f32, f32) = (1.0, 200.0);

    /// Every value at the closest one in its range; one that is no number takes the default.
    pub fn clamped(self) -> Self {
        let fit = |v: f32, (min, max): (f32, f32), default: f32| if v.is_nan() { default } else { v.clamp(min, max) };
        let d = Self::default();
        Self {
            distortion: fit(self.distortion, Self::DISTORTION, d.distortion),
            granularity: fit(self.granularity, Self::GRANULARITY, d.granularity),
            spatter_size: fit(self.spatter_size, Self::SPATTER_SIZE, d.spatter_size),
            spatter_amount: fit(self.spatter_amount, Self::SPATTER_AMOUNT, d.spatter_amount),
        }
    }
}

/// The spray of one dab, in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spray {
    tip: AirbrushTip,
    /// The brush diameter the dab was made with.
    size: f32,
    /// Half the spray's width across the lean, and half its length along it.
    pub(crate) radius: f32,
    long: f32,
    /// Where the pen leans, as a unit vector (y up).
    lean: (f32, f32),
    /// The cone's length and half its widest width; zero without one.
    cone: (f32, f32),
    seed: u64,
}

impl Spray {
    pub(crate) fn new(tip: AirbrushTip, size: f32, p: &StrokePoint, seed: u64) -> Self {
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let distance = if p.pressure_present { 1.0 - finite(p.pressure).clamp(0.0, 1.0) } else { NO_PEN_DISTANCE };
        let radius = (size * distance).max(NOZZLE_PX).min(size).max(1.0) / 2.0;
        let (x, y) = (finite(p.tilt_x), -finite(p.tilt_y));
        let lean = x.hypot(y);
        let direction = if lean > 0.0 { (x / lean, y / lean) } else { (1.0, 0.0) };
        let lean = lean.min(MAX_LEAN).to_radians();
        let open = size * tip.distortion * (lean.sin() / CONE_LEAN.to_radians().sin()).min(1.0);
        Self { tip, size, radius, long: radius * lean.cos().powf(-STRETCH), lean: direction, cone: (CONE.0 * open, CONE.1 * open), seed }
    }
}

/// A blob: its centre in the tip's coordinates and its radius.
type Blob = (f32, f32, f32);

/// The coverage of a dab's [`Spray`].
#[derive(Clone, Copy)]
pub(crate) struct SprayTip {
    spray: Spray,
    profile: TipProfile,
    /// Strength of the closed spray under the blobs, and of the blobs.
    body: f32,
    blob_strength: f32,
    blobs: [Blob; MAX_BLOBS],
    blob_count: usize,
}

impl SprayTip {
    pub(crate) fn new(spray: Spray, hardness: f32, index: u64) -> Self {
        let tip = spray.tip;
        let r = |salt: u64| rand01(spray.seed, index, stream::SPATTER + salt);
        let over = tip.spatter_size - AirbrushTip::SPATTER_SIZE.0;
        // The dabs of a stroke overlap many times over, so the closed spray fades fast for the blobs to show.
        let body = (1.0 - over / (ALL_BLOBS - AirbrushTip::SPATTER_SIZE.0)).clamp(0.0, 1.0).powi(4);
        let mut blobs = [(0.0, 0.0, 0.0); MAX_BLOBS];
        let mut blob_count = 0;
        if over > 0.0 {
            // Fewer than one blob per dab on average for a small amount; the first dab always has one, so a click marks.
            let mean = 0.25 * (tip.spatter_amount / 10.0).powf(0.6);
            let least = usize::from(index == 0);
            // A blob under 1 px can lie between four pixel centres (a pixel's half diagonal is 0.71 px) and paint
            // nothing, so the first dab's blobs are never smaller.
            let smallest = if index == 0 { 1.0 } else { 0.5 };
            blob_count = ((mean + r(0)) as usize).clamp(least, MAX_BLOBS);
            for (k, blob) in (1u64..).zip(blobs.iter_mut().take(blob_count)) {
                let r = |n: u64| r(8 * k + n);
                let (along, across) = spray.place([r(0), r(1), r(2)]);
                *blob = (along, across, (tip.spatter_size * spray.size / 3.0 * (0.4 + 0.6 * r(3))).max(smallest));
            }
        }
        Self { spray, profile: TipProfile::new(spray.radius, hardness), body, blob_strength: (over / 0.05).clamp(0.0, 1.0), blobs, blob_count }
    }

    /// The pixels the dab can paint. Only an unturned tip gets a tight box around the cone.
    pub(crate) fn rect(&self, d: &Dab) -> Rect {
        let s = &self.spray;
        let edge = self.profile.reach() / s.radius;
        let blob = self.blobs.iter().take(self.blob_count).map(|b| b.2).fold(0.0, f32::max);
        let far = (s.cone.0 * (1.0 + CONE_BLUR.1), s.cone.1 * (1.0 + CONE_BLUR.0));
        let (dx, dy) = s.lean;
        let round = ((s.long * dx).hypot(s.radius * dy) * edge, (s.long * dy).hypot(s.radius * dx) * edge);
        // Half the box around the closed spray, and the corners of the cone, which points away from the lean.
        let xs = [-round.0, round.0, -dx * far.0 - dy * far.1, -dx * far.0 + dy * far.1];
        let ys = [-round.1, round.1, -dy * far.0 + dx * far.1, -dy * far.0 - dx * far.1];
        let (low, high) = (|v: [f32; 4]| v.into_iter().fold(0.0, f32::min) - blob - 1.0, |v: [f32; 4]| v.into_iter().fold(0.0, f32::max) + blob + 1.0);
        if d.angle == 0.0 && !d.flip_x && !d.flip_y && d.proj_scale >= 0.999 {
            let (cx, cy) = (d.center.x.floor() as i32, d.center.y.floor() as i32);
            let px = |v: f32| v.ceil() as i32;
            return Rect::new(
                cx.saturating_sub(px(-low(xs))),
                cy.saturating_sub(px(high(ys))),
                cx.saturating_add(px(high(xs))).saturating_add(1),
                cy.saturating_add(px(-low(ys))).saturating_add(1),
            );
        }
        let reach = (s.long * edge).max(far.0.hypot(far.1)) + blob;
        crate::render::rect_around(d, reach)
    }

    /// Coverage at (`u`, `v`) from the dab's centre in the tip's coordinates (y up), for document pixel (`x`, `y`), and how
    /// far out of the spray that is (0 its middle, 1 its edge). `None` outside it.
    pub(crate) fn at(&self, (u, v): (f32, f32), (x, y): (i32, i32)) -> Option<(f32, f32)> {
        let (dx, dy) = self.spray.lean;
        let (along, across) = (u * dx + v * dy, v * dx - u * dy);
        let mut value = 0.0f32;
        if self.body > 0.0 {
            value = self.body * self.shape(along, across);
        }
        for (a, c, radius) in self.blobs.iter().take(self.blob_count) {
            let t = 1.0 - ((along - a).powi(2) + (across - c).powi(2)) / (radius * radius);
            value = value.max(self.blob_strength * t.max(0.0).powi(2));
        }
        if value > 0.0 && self.spray.tip.granularity > 0.0 {
            value *= self.grain(x, y);
        }
        // Wet Edges darkens the rim: by the distance from the middle, or by the coverage where the cone has none.
        let rim = if self.spray.cone.0 > 0.0 { 1.0 - value } else { (along * self.spray.radius / self.spray.long).hypot(across) / self.spray.radius };
        (value > 0.0).then_some((value, rim.clamp(0.0, 1.0)))
    }

    /// The closed spray.
    fn shape(&self, along: f32, across: f32) -> f32 {
        if self.spray.radius >= SMALL_RADIUS {
            return self.sample(along, across);
        }
        let sum: f32 = SUBPIXEL.iter().flat_map(|a| SUBPIXEL.map(|c| self.sample(along + a, across + c))).sum();
        sum / (SUBPIXEL.len() * SUBPIXEL.len()) as f32
    }

    fn sample(&self, along: f32, across: f32) -> f32 {
        let s = &self.spray;
        let spot = self.profile.coverage((along * s.radius / s.long).hypot(across));
        let (length, half) = s.cone;
        let away = -along;
        if length <= 0.0 || away <= 0.0 {
            return spot;
        }
        let width = half * (away / length).min(1.0);
        let side = (width - across.abs()) / (1.0 + CONE_BLUR.0 * width) + 0.5;
        let end = (length - away) / (1.0 + CONE_BLUR.1 * length) + 0.5;
        spot.max(side.clamp(0.0, 1.0) * end.clamp(0.0, 1.0))
    }

    /// The grain at a document pixel: it belongs to the paper, so the gaps stay open however many dabs overlap.
    fn grain(&self, x: i32, y: i32) -> f32 {
        let (fx, fy) = (x as f32 / GRAIN_PX, y as f32 / GRAIN_PX);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |dx: i32, dy: i32| hash2((x0 as i32).saturating_add(dx), (y0 as i32).saturating_add(dy), GRAIN_SALT ^ self.spray.seed);
        let row = |dy: i32| at(0, dy) * (1.0 - tx) + at(1, dy) * tx;
        let n = row(0) * (1.0 - ty) + row(1) * ty;
        ((n - 0.5 * self.spray.tip.granularity) / 0.1 + 0.5).clamp(0.0, 1.0)
    }
}

impl Spray {
    /// A random place in the spray for three numbers in 0..1: along the lean and across it.
    fn place(&self, [which, a, b]: [f32; 3]) -> (f32, f32) {
        let (length, half) = self.cone;
        let cone = length * half;
        if which * (cone + std::f32::consts::PI * self.radius * self.long) < cone {
            let away = a.sqrt();
            return (-away * length, away * half * (2.0 * b - 1.0));
        }
        let (sin, cos) = (std::f32::consts::TAU * b).sin_cos();
        (a.sqrt() * cos * self.long, a.sqrt() * sin * self.radius)
    }
}
