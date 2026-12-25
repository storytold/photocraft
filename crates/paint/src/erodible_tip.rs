//! Brush tips that wear down while they paint, like a pencil, and can be sharpened again (#28360).
//!
//! A tip is a small solid standing on the paper. What it prints is its cross-section at the height it
//! has worn down to, so an upright tip needs one number, the worn height, instead of a height map.
//! A cone (Point) and a dome (Round) print wider as they wear; the prisms (Flat, Square, Triangle)
//! have the same section at every height. Sizes and rates were measured at a 60 px tip.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::StrokePoint;
use crate::tile::GrayTile;

/// Largest diameter of an erodible tip, in pixels.
pub const MAX_ERODIBLE_SIZE: f32 = 300.0;

/// Height a tip of full softness loses per pixel of travel, in pixels. A cone's print widens by twice that.
const WEAR_PER_PIXEL: f32 = 0.006_25;
/// Diameter of a fresh cone's print, as a share of the size.
const POINT_PRINT: f32 = 1.0 / 12.0;
/// How much wider full pen pressure makes a cone's print than the lightest, as a share of the size.
const POINT_PRESSURE: f32 = 1.0 / 15.0;
/// Up to this pressure a pen prints like a mouse.
const LIGHT_PRESSURE: f32 = 0.1;
/// How high above the paper the middle of a fresh dome stands, as a share of its radius (its print is 0.6 of the size).
const DOME_HEIGHT: f32 = 0.8;
/// A tilted cone paints with its side: the extra diameter lying flat, as a share of the size.
const POINT_SIDE: f32 = 0.444;
/// How far a tip lying flat paints from the pointer, as a share of the size.
const TILT_SHIFT: f32 = 1.06;
/// The narrowest a tilted print gets along the tilt.
const MIN_TILT_SCALE: f32 = 0.05;

/// The solid an erodible tip is cut from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum ErodibleShape {
    #[default]
    Point,
    Flat,
    Round,
    Square,
    /// Points down.
    Triangle,
}

impl ErodibleShape {
    /// Every shape, in the order of the menu and of the `.abr` shape number.
    pub const ALL: [Self; 5] = [Self::Point, Self::Flat, Self::Round, Self::Square, Self::Triangle];
}

/// An erodible tip and how far it has worn.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct ErodibleTip {
    pub shape: ErodibleShape,
    /// 0..1: how fast the tip wears; 0 keeps it sharp.
    pub softness: f32,
    /// The height worn off so far, in pixels. Sharpening sets it to 0.
    pub wear: f32,
    /// The shape menu shows "Custom" until the next stroke. It changes nothing else.
    pub custom: bool,
}

impl Default for ErodibleTip {
    fn default() -> Self {
        Self { shape: ErodibleShape::Point, softness: 0.5, wear: 0.0, custom: false }
    }
}

/// What a tip prints at one step of a stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Print {
    pub diameter: f32,
    /// How much a tilted pen narrows the print along the tilt (1: upright).
    pub tilt_scale: f32,
    /// Where the print lies from the pointer, in document pixels.
    pub offset: (f64, f64),
}

impl ErodibleTip {
    /// The tip as new.
    pub fn sharpened(self) -> Self {
        Self { wear: 0.0, custom: false, ..self }
    }

    /// The tip after painting `distance` pixels.
    pub fn worn(self, distance: f64) -> Self {
        let lost = distance as f32 * self.softness.clamp(0.0, 1.0) * WEAR_PER_PIXEL;
        // No tip is higher than its size; the cap also keeps the sum finite.
        let wear = if lost.is_finite() { (self.wear.max(0.0) + lost).min(MAX_ERODIBLE_SIZE) } else { self.wear };
        Self { wear, custom: false, ..self }
    }

    /// Whether every number is in its range.
    pub fn is_valid(&self) -> bool {
        (0.0..=1.0).contains(&self.softness) && self.wear.is_finite() && self.wear >= 0.0
    }

    /// The outline of a tip with corners, filling its tile; `None` for the shapes that print a disc.
    pub fn bitmap(&self) -> Option<&'static GrayTile> {
        static SQUARE: OnceLock<GrayTile> = OnceLock::new();
        static TRIANGLE: OnceLock<GrayTile> = OnceLock::new();
        match self.shape {
            ErodibleShape::Point | ErodibleShape::Flat | ErodibleShape::Round => None,
            ErodibleShape::Square => Some(SQUARE.get_or_init(|| GrayTile::from_fn(64, 64, |_, _| 1.0))),
            ErodibleShape::Triangle => Some(TRIANGLE.get_or_init(|| {
                let (w, h) = (240, 228);
                GrayTile::from_fn(w, h, |x, y| {
                    let half = (1.0 - (y as f32 + 0.5) / h as f32) * w as f32 / 2.0;
                    (half - (x as f32 + 0.5 - w as f32 / 2.0).abs() + 0.5).clamp(0.0, 1.0)
                })
            })),
        }
    }

    /// The print of a tip `size` pixels across under `p`'s pressure and tilt.
    pub(crate) fn print(&self, size: f32, p: &StrokePoint) -> Print {
        // Both axes at 90 degrees lean further than flat: the direction takes the whole length, the angle stops at flat.
        let lean = Some(p.tilt_x.hypot(p.tilt_y)).filter(|l| l.is_finite()).unwrap_or(0.0);
        let (sin, cos) = lean.min(90.0).to_radians().sin_cos();
        let wear = if self.wear.is_finite() { self.wear.max(0.0) } else { 0.0 };
        let diameter = match self.shape {
            ErodibleShape::Point => {
                let pressed = if p.pressure_present { ((p.pressure - LIGHT_PRESSURE) / (1.0 - LIGHT_PRESSURE)).clamp(0.0, 1.0) } else { 0.0 };
                (size * (POINT_PRINT + POINT_PRESSURE * pressed + POINT_SIDE * sin * sin)).max(1.0) + 2.0 * wear
            }
            ErodibleShape::Round => {
                let r = size / 2.0;
                let height = (DOME_HEIGHT * r - wear).max(0.0);
                2.0 * (r * r - height * height).max(0.0).sqrt()
            }
            ErodibleShape::Flat | ErodibleShape::Square | ErodibleShape::Triangle => size,
        };
        let shift = if lean > 0.0 { size * TILT_SHIFT * sin / lean } else { 0.0 };
        let offset = if lean > 0.0 { (f64::from(shift * p.tilt_x), f64::from(shift * p.tilt_y)) } else { (0.0, 0.0) };
        Print { diameter: diameter.min(size), tilt_scale: (cos * cos).max(MIN_TILT_SCALE), offset }
    }
}
