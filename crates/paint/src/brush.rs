//! The brush model: tip shape plus Photoshop-style dynamics sections, all plain serde data.
//!
//! Every section is optional (an `enabled` flag, or a neutral default), so a partial JSON object
//! such as `{"size": 40, "scattering": {"enabled": true, "scatter": {"jitter": 2.0}}}` deserialises
//! onto the defaults. Field names are camelCase in JSON, matching the command parameters.
//!
//! Units: sizes are pixels, angles are degrees, every percentage is a 0..1 fraction (scatter and
//! texture scale may exceed 1, like Photoshop's 1000 % scatter).

use craft_tracked::Tracked;
use photocraft_color::BlendMode;
use serde::{Deserialize, Serialize};

use crate::bristle::{BristleTip, MAX_BRISTLE_SIZE};
use crate::curve::ResponseCurve;
use crate::mixer::MixerSettings;
use crate::tile::{GrayTile, StoredTile};

/// Largest brush diameter accepted by the rasterizer and brush controls.
pub const MAX_BRUSH_SIZE: f32 = 5000.0;

/// Largest Scatter amount (primary and Dual Brush): 10 = 1000 %, the Brush Settings slider's top.
/// Beyond it a dab could land arbitrarily far away, and an unbounded amount overflowed the dab
/// centre to infinity (#977).
pub const MAX_SCATTER: f32 = 10.0;

/// What drives a dynamic parameter (Photoshop's "Control" pop-ups).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    #[default]
    Off,
    /// Ramp over `fadeSteps` spacing steps (from full to the minimum).
    Fade,
    PenPressure,
    PenTilt,
    StylusWheel,
    /// Barrel rotation of the stylus.
    Rotation,
    /// Angle only: the direction of the first stroke segment.
    InitialDirection,
    /// Angle only: the current stroke direction.
    Direction,
}

/// One dynamic parameter: random jitter plus a controller with a floor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Dynamic {
    /// 0..1 random variation per dab (for scatter: the amount, may exceed 1).
    pub jitter: f32,
    pub control: Control,
    /// Steps for [`Control::Fade`].
    pub fade_steps: u32,
    /// 0..1 floor the control/jitter may reduce the value to (minimum diameter, roundness, depth…).
    pub minimum: f32,
    /// This dynamic's own response to its control (Fade, Pen Pressure, Pen Tilt, Stylus Wheel,
    /// Rotation), applied after the global pen curve. Linear by default. Always written to JSON, so
    /// a `tools.setBrush` patch can set it back to linear. Angle Jitter's controls ignore it.
    pub curve: ResponseCurve,
}

impl Default for Dynamic {
    fn default() -> Self {
        Self { jitter: 0.0, control: Control::Off, fade_steps: 25, minimum: 0.0, curve: ResponseCurve::LINEAR }
    }
}

impl Dynamic {
    pub const fn controlled(control: Control) -> Self {
        Self { jitter: 0.0, control, fade_steps: 25, minimum: 0.0, curve: ResponseCurve::LINEAR }
    }
    pub const fn jitter(jitter: f32) -> Self {
        Self { jitter, control: Control::Off, fade_steps: 25, minimum: 0.0, curve: ResponseCurve::LINEAR }
    }
    pub fn is_active(&self) -> bool {
        self.jitter > 0.0 || self.control != Control::Off
    }
}

/// The brush tip bitmap source.
///
/// A loaded [`TipShape::Stored`] tip serialises as `sampled` (its full bitmap), so tool presets,
/// recorded actions and `brush.get` see the same JSON as for an embedded tip.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum TipShape {
    /// Computed round/elliptical tip (hardness, angle, roundness).
    #[default]
    Round,
    /// Sampled tip: grayscale bitmap where 1 = full paint. Scaled so its larger side equals `size`.
    Sampled(GrayTile),
    /// A sampled tip its owner (the preset store) keeps outside the settings and loads on demand.
    Stored(StoredTile),
    /// Computed tip made of single bristles (#28359). It has no hardness, roundness or flips.
    Bristle(BristleTip),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum TipShapeOut<'a> {
    Round,
    Sampled(&'a GrayTile),
    Stored(&'a StoredTile),
    Bristle(&'a BristleTip),
}

impl Serialize for TipShape {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            TipShape::Round => TipShapeOut::Round,
            TipShape::Sampled(g) => TipShapeOut::Sampled(g),
            TipShape::Stored(r) => match r.full.as_deref() {
                Some(g) => TipShapeOut::Sampled(g),
                None => TipShapeOut::Stored(r),
            },
            TipShape::Bristle(t) => TipShapeOut::Bristle(t),
        }
        .serialize(s)
    }
}

impl TipShape {
    /// The bitmap a sampled tip paints with (a stored tip's full bitmap, or its preview while it
    /// isn't loaded); `None` for a computed tip.
    pub fn bitmap(&self) -> Option<&GrayTile> {
        match self {
            TipShape::Round | TipShape::Bristle(_) => None,
            TipShape::Sampled(g) => Some(g),
            TipShape::Stored(r) => Some(r.bitmap()),
        }
    }
    /// Whether the tip paints with its full bitmap: false only for a stored tip whose bitmap isn't loaded.
    pub fn is_loaded(&self) -> bool {
        match self {
            TipShape::Stored(r) => r.is_loaded(),
            TipShape::Round | TipShape::Sampled(_) | TipShape::Bristle(_) => true,
        }
    }
    /// The tip's real pixel size (a stored tip's, not its preview's); `None` for a computed tip.
    pub fn bitmap_size(&self) -> Option<(u32, u32)> {
        match self {
            TipShape::Round | TipShape::Bristle(_) => None,
            TipShape::Sampled(g) => Some((g.width, g.height)),
            TipShape::Stored(r) => Some((r.width, r.height)),
        }
    }
    /// The bristles of a bristle tip.
    pub fn bristles(&self) -> Option<&BristleTip> {
        match self {
            TipShape::Bristle(t) => Some(t),
            TipShape::Round | TipShape::Sampled(_) | TipShape::Stored(_) => None,
        }
    }
    /// How far a dab of the tip prints, for one brush diameter: a bristle tip's print is wider than its Size.
    pub fn reach(&self) -> f32 {
        self.bristles().map_or(1.0, |t| t.reach())
    }
    /// The largest diameter the tip takes, in pixels.
    pub fn max_size(&self) -> f32 {
        if self.bristles().is_some() { MAX_BRISTLE_SIZE } else { MAX_BRUSH_SIZE }
    }
}

/// Shape Dynamics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct ShapeDynamics {
    pub enabled: bool,
    /// Size jitter / control; `minimum` is Photoshop's Minimum Diameter.
    pub size: Dynamic,
    /// Tilt Scale, 0..2 (0–200 %): with the size control on Pen Tilt, how much a tilted pen
    /// stretches the tip's height (before the tip angle is applied): the height is scaled by
    /// `1 + tiltScale × tilt / 90°`, the width is unchanged, and 0 leaves the tip alone.
    /// Without effect where Brush Projection lengthens the tip.
    pub tilt_scale: f32,
    /// Angle jitter (fraction of ±180°) / control.
    pub angle: Dynamic,
    /// Roundness jitter / control; `minimum` is Minimum Roundness.
    pub roundness: Dynamic,
    pub flip_x_jitter: bool,
    pub flip_y_jitter: bool,
    /// Brush Projection: the pen's tilt and barrel rotation are applied to the tip as a
    /// projection (it turns with the pen; a computed round tip without a Roundness control or jitter
    /// lengthens along the tilt direction, any other is foreshortened there).
    pub brush_projection: bool,
}

impl ShapeDynamics {
    /// Whether this enabled section can vary a dab's size, angle, roundness, flips or projection.
    /// Stored sliders and controls do not affect rendering while the section is disabled.
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.size.control != Control::Off
                || self.size.jitter != 0.0
                || self.angle.control != Control::Off
                || self.angle.jitter != 0.0
                || self.roundness.control != Control::Off
                || self.roundness.jitter != 0.0
                || self.flip_x_jitter
                || self.flip_y_jitter
                || self.brush_projection)
    }
}

/// Scattering.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Scattering {
    pub enabled: bool,
    /// `jitter` = scatter amount (1.0 = 100 %: up to one radius of displacement); control scales it.
    pub scatter: Dynamic,
    /// Scatter radially instead of only perpendicular to the stroke.
    pub both_axes: bool,
    /// Dabs per spacing step (1..16).
    pub count: u32,
    /// Count jitter / control (reduces the count towards 1).
    pub count_jitter: Dynamic,
}

impl Default for Scattering {
    fn default() -> Self {
        Self { enabled: false, scatter: Dynamic::default(), both_axes: false, count: 1, count_jitter: Dynamic::default() }
    }
}

/// How a grayscale mask (texture or dual tip) combines with the brush coverage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum MaskMode {
    #[default]
    Multiply,
    Subtract,
    Darken,
    Overlay,
    ColorDodge,
    ColorBurn,
    LinearBurn,
    HardMix,
    LinearHeight,
    Height,
}

/// Procedural pattern styles (generated deterministically; no bundled pattern files).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum PatternStyle {
    /// Smooth value noise.
    #[default]
    Noise,
    /// Woven canvas.
    Canvas,
    /// Fibrous paper tooth.
    Paper,
    /// Halftone-like dots.
    Dots,
    /// A dried watercolour wash: lighter backrun blooms rimmed by darker dried lines over a gentle
    /// mottle, with fine paper tooth and granulation specks.
    Wash,
}

/// A texture pattern: a procedural generator or an explicit grayscale tile (tiled infinitely).
/// A loaded [`Pattern::Stored`] tile serialises as `tile`, like [`TipShape::Stored`].
#[derive(Clone, Debug, PartialEq, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum Pattern {
    Procedural {
        style: PatternStyle,
        size: u32,
        seed: u32,
    },
    Tile(GrayTile),
    /// A tile its owner (the preset store) keeps outside the settings and loads on demand.
    Stored(StoredTile),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum PatternOut<'a> {
    Procedural { style: PatternStyle, size: u32, seed: u32 },
    Tile(&'a GrayTile),
    Stored(&'a StoredTile),
}

impl Serialize for Pattern {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Pattern::Procedural { style, size, seed } => PatternOut::Procedural { style: *style, size: *size, seed: *seed },
            Pattern::Tile(g) => PatternOut::Tile(g),
            Pattern::Stored(r) => match r.full.as_deref() {
                Some(g) => PatternOut::Tile(g),
                None => PatternOut::Stored(r),
            },
        }
        .serialize(s)
    }
}

impl Pattern {
    /// The tile a bitmap pattern textures with (a stored tile's full bitmap, or its preview while
    /// it isn't loaded); `None` for a procedural pattern.
    pub fn bitmap(&self) -> Option<&GrayTile> {
        match self {
            Pattern::Procedural { .. } => None,
            Pattern::Tile(g) => Some(g),
            Pattern::Stored(r) => Some(r.bitmap()),
        }
    }
}

impl Default for Pattern {
    fn default() -> Self {
        Pattern::Procedural { style: PatternStyle::Paper, size: 128, seed: 1 }
    }
}

/// The seed only [`Pattern::placeholder`] has: the panel gives 1, and the built-in presets have small ones.
const PLACEHOLDER_SEED: u32 = u32::MAX;

impl Pattern {
    /// The generated pattern that stands for the library pattern [`Texture::pattern_id`] names until its tile is there.
    /// Any other generated pattern is the brush's own, also next to an id: earlier builds kept the id of the library
    /// pattern chosen before it, and saved both.
    pub fn placeholder() -> Self {
        Pattern::Procedural { style: PatternStyle::Paper, size: 128, seed: PLACEHOLDER_SEED }
    }

    /// Whether this is [`Self::placeholder`], whose size the Texture page can change.
    pub fn is_placeholder(&self) -> bool {
        matches!(self, Pattern::Procedural { seed: PLACEHOLDER_SEED, .. })
    }
}

/// Texture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Texture {
    pub enabled: bool,
    pub pattern: Pattern,
    /// The id of the library pattern `pattern` was made from; `None` once `pattern` is anything else. The pattern
    /// picker shows it as selected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern_id: Option<String>,
    pub invert: bool,
    /// Pattern scale (1 = 100 %).
    pub scale: f32,
    /// -1..1 (Photoshop's -150..150 mapped to ±1).
    pub brightness: f32,
    /// -1..1: Photoshop's -50..0 mapped to -1..0 and its 0..100 to 0..1.
    pub contrast: f32,
    /// Apply the texture to every dab (enables depth jitter) instead of once to the stroke.
    pub each_tip: bool,
    pub mode: MaskMode,
    /// 0..1.
    pub depth: f32,
    /// Depth jitter / control (per tip only); `minimum` is Minimum Depth.
    pub depth_jitter: Dynamic,
}

impl Texture {
    /// A pattern value (0..1) after Brightness, Contrast and Invert: the value the mode combines
    /// with the brush. Measured against Photoshop (#3340): Brightness shifts the pattern by
    /// `brightness / 255` (±150 moves it 150 levels of 255, not all the way to white or black);
    /// positive Contrast steepens it around mid-grey by `1 / (1 − c/100)` after the shift (100 is
    /// a threshold), negative Contrast flattens it by `1 + c/100` before the shift; Invert is last.
    pub fn level(&self, v: f32) -> f32 {
        let b = if self.brightness.is_finite() { self.brightness.clamp(-1.0, 1.0) * (150.0 / 255.0) } else { 0.0 };
        let c = if self.contrast.is_finite() { self.contrast.clamp(-1.0, 1.0) } else { 0.0 };
        let x = if c >= 0.0 { (v + b - 0.5) / (1.0 - c).max(1e-4) + 0.5 } else { (v - 0.5) * (1.0 + c / 2.0) + 0.5 + b };
        let x = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.5 };
        if self.invert { 1.0 - x } else { x }
    }
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            enabled: false,
            pattern: Pattern::default(),
            pattern_id: None,
            invert: false,
            scale: 1.0,
            brightness: 0.0,
            contrast: 0.0,
            each_tip: false,
            mode: MaskMode::Multiply,
            depth: 1.0,
            depth_jitter: Dynamic::default(),
        }
    }
}

/// Dual Brush: a second tip stroked along the same path; the stroke is masked by it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct DualBrush {
    pub enabled: bool,
    pub mode: MaskMode,
    pub tip: TipShape,
    pub size: f32,
    pub hardness: f32,
    pub roundness: f32,
    pub angle: f32,
    pub spacing: f32,
    pub scatter: f32,
    pub both_axes: bool,
    pub count: u32,
    pub flip: bool,
}

impl Default for DualBrush {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: MaskMode::Multiply,
            tip: TipShape::Round,
            size: 20.0,
            hardness: 1.0,
            roundness: 1.0,
            angle: 0.0,
            spacing: 0.25,
            scatter: 0.0,
            both_axes: false,
            count: 1,
            flip: false,
        }
    }
}

/// Color Dynamics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct ColorDynamics {
    pub enabled: bool,
    /// Vary every dab (true) or once per stroke (false).
    pub per_tip: bool,
    /// Foreground/background mix jitter / control.
    pub fg_bg: Dynamic,
    /// 0..1 fraction of ±half the hue wheel.
    pub hue_jitter: f32,
    pub saturation_jitter: f32,
    pub brightness_jitter: f32,
    /// -1 (fully desaturated) .. 1 (fully saturated).
    pub purity: f32,
}

impl Default for ColorDynamics {
    fn default() -> Self {
        Self { enabled: false, per_tip: true, fg_bg: Dynamic::default(), hue_jitter: 0.0, saturation_jitter: 0.0, brightness_jitter: 0.0, purity: 0.0 }
    }
}

/// Transfer: per-dab opacity ceiling and flow, plus the Mixer Brush's wetness and mix.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Transfer {
    pub enabled: bool,
    pub opacity: Dynamic,
    pub flow: Dynamic,
    /// Wetness Jitter / control (Mixer Brush only): scales the Wet setting per dab.
    pub wetness: Dynamic,
    /// Mix Jitter / control (Mixer Brush only): scales the Mix setting per dab.
    pub mix: Dynamic,
}

/// The sections a lock can hold (the lock icons in Photoshop's Brush Settings list): a locked
/// section keeps its settings when another brush preset is picked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct SectionLocks {
    pub shape_dynamics: bool,
    pub scattering: bool,
    pub texture: bool,
    pub dual_brush: bool,
    pub color_dynamics: bool,
    pub transfer: bool,
    pub pose: bool,
    pub noise: bool,
    pub wet_edges: bool,
    pub build_up: bool,
    pub smoothing: bool,
    pub protect_texture: bool,
}

/// Brush Pose: fixed values used for the selected stylus-component overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(from = "PoseWire", into = "PoseWire")]
pub struct Pose {
    pub enabled: bool,
    /// Degrees, -90..90 (W3C Pointer Events convention).
    pub tilt_x: f32,
    pub tilt_y: f32,
    /// Degrees 0..360.
    pub rotation: f32,
    /// 0..1.
    pub pressure: f32,
    pub override_tilt_x: bool,
    pub override_tilt_y: bool,
    pub override_rotation: bool,
    pub override_pressure: bool,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            enabled: false,
            tilt_x: 0.0,
            tilt_y: 0.0,
            rotation: 0.0,
            pressure: 1.0,
            override_tilt_x: false,
            override_tilt_y: false,
            override_rotation: false,
            override_pressure: false,
        }
    }
}

// Old presets used one combined flag. Keep that JSON input and readback while the
// model has only the two independent sources of truth. Explicit axis fields win.
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PoseWire {
    enabled: bool,
    tilt_x: f32,
    tilt_y: f32,
    rotation: f32,
    pressure: f32,
    override_tilt: bool,
    #[serde(default, deserialize_with = "pose_axis_bool")]
    override_tilt_x: Option<bool>,
    #[serde(default, deserialize_with = "pose_axis_bool")]
    override_tilt_y: Option<bool>,
    override_rotation: bool,
    override_pressure: bool,
}

// Missing axis keys migrate from the old flag; a present null/non-boolean is an error.
fn pose_axis_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

impl Default for PoseWire {
    fn default() -> Self {
        Self {
            enabled: false,
            tilt_x: 0.0,
            tilt_y: 0.0,
            rotation: 0.0,
            pressure: 1.0,
            override_tilt: false,
            override_tilt_x: None,
            override_tilt_y: None,
            override_rotation: false,
            override_pressure: false,
        }
    }
}

impl From<PoseWire> for Pose {
    fn from(p: PoseWire) -> Self {
        Self {
            enabled: p.enabled,
            tilt_x: p.tilt_x,
            tilt_y: p.tilt_y,
            rotation: p.rotation,
            pressure: p.pressure,
            override_tilt_x: p.override_tilt_x.unwrap_or(p.override_tilt),
            override_tilt_y: p.override_tilt_y.unwrap_or(p.override_tilt),
            override_rotation: p.override_rotation,
            override_pressure: p.override_pressure,
        }
    }
}

impl From<Pose> for PoseWire {
    fn from(p: Pose) -> Self {
        Self {
            enabled: p.enabled,
            tilt_x: p.tilt_x,
            tilt_y: p.tilt_y,
            rotation: p.rotation,
            pressure: p.pressure,
            override_tilt: p.override_tilt_x && p.override_tilt_y,
            override_tilt_x: Some(p.override_tilt_x),
            override_tilt_y: Some(p.override_tilt_y),
            override_rotation: p.override_rotation,
            override_pressure: p.override_pressure,
        }
    }
}

/// Stroke smoothing (Photoshop's Smoothing % and its options).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct Smoothing {
    /// Switch smoothing off without discarding its amount or mode. Old presets remain enabled.
    pub enabled: bool,
    /// 0..1.
    pub amount: f32,
    /// Lazy-mouse: paint only when the pointer pulls a string of `amount × 300 px` taut
    /// ([`crate::dynamics::MAX_STRING_PX`], screen pixels before Adjust for Zoom).
    pub pulled_string: bool,
    /// Keep catching up with the pointer while it pauses (uses point timestamps).
    pub catch_up: bool,
    /// Finish the stroke at the last pointer position. No effect in Pulled String Mode, where the
    /// stroke ends the string's length behind the pointer (measured, #11888).
    pub catch_up_on_end: bool,
    /// Divide the string length by the view zoom (the command's `zoom` param).
    pub adjust_for_zoom: bool,
}

impl Default for Smoothing {
    fn default() -> Self {
        Self { enabled: true, amount: 0.0, pulled_string: false, catch_up: true, catch_up_on_end: false, adjust_for_zoom: true }
    }
}

/// A conversion into the colour a stroke's target takes, such as the grey the Pencil writes onto a mask.
/// It is set once when a stroke's brush is prepared.
#[derive(Clone)]
pub struct TargetColor(std::sync::Arc<dyn Fn([f32; 4]) -> [f32; 4] + Send + Sync>);

impl TargetColor {
    /// `convert` takes and returns straight RGBA and must give the same result every time.
    pub fn new(convert: impl Fn([f32; 4]) -> [f32; 4] + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(convert))
    }

    pub fn apply(&self, c: [f32; 4]) -> [f32; 4] {
        (self.0)(c)
    }
}

impl std::fmt::Debug for TargetColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TargetColor")
    }
}

/// Equal only to its own clones: two conversions can't be compared.
impl PartialEq for TargetColor {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A complete brush: tip shape, dynamics, and stroke-level options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct BrushSettings {
    /// Diameter in pixels.
    pub size: f32,
    /// 0 (soft) ..1 (hard). Computed tips only.
    pub hardness: f32,
    /// Spacing between dabs as a fraction of the diameter.
    pub spacing: f32,
    /// Photoshop's Spacing checkbox. Off: the pointer's speed sets the spacing (one dab every
    /// [`crate::dynamics::SPEED_SPACING_MS`] of stroke time; without timestamps, by distance).
    pub spacing_enabled: bool,
    /// Maximum coverage for the whole stroke.
    pub opacity: f32,
    /// Per-dab coverage.
    pub flow: f32,
    /// Shortcut for Shape Dynamics › Size › Pen Pressure (the options-bar button).
    #[serde(alias = "pressure_size")]
    pub pressure_size: bool,
    /// Transient preparation of the Background Eraser, and of the Brush in Indexed Color and Bitmap
    /// documents: retain the pre-Pencil-floor dab sizes.
    /// Never persisted in a brush preset or exposed as a user setting.
    #[doc(hidden)]
    #[serde(skip)]
    pub pencil_pressure_floor_disabled: bool,
    /// Transient Pencil preparation: the tip's Hardness from before the Pencil made it hard. It
    /// only picks the measured rim of the aliased round tip (#17699); `None` takes `hardness`.
    /// Never persisted in a brush preset or exposed as a user setting.
    #[doc(hidden)]
    #[serde(skip)]
    pub pencil_rim_hardness: Option<f32>,
    /// Shortcut for Transfer › Opacity › Pen Pressure.
    #[serde(alias = "pressure_opacity")]
    pub pressure_opacity: bool,
    /// Straight RGBA colour (display RGB). Commands fill it from the foreground colour.
    pub color: [f32; 4],
    /// The inks `color` was picked as (its sRGB colour, the CMYK values), for a CMYK target: the
    /// stroke paints exactly these, since an sRGB round trip does not give them back (#4344).
    /// Only valid while `color` is that sRGB colour; ignored with Color Dynamics.
    #[serde(skip)]
    pub color_cmyk: Option<([f32; 3], [f32; 4])>,
    /// The L (0..100), a and b (-128..127) `color` was picked as, with its sRGB colour, for a Lab target: like
    /// `color_cmyk`, painted as they are, since sRGB clips them (#28551). Set for the Pencil only.
    #[serde(skip)]
    pub color_lab: Option<([f32; 3], [f32; 3])>,
    /// Background colour for Color Dynamics' foreground/background jitter.
    pub background: [f32; 4],
    /// Transient: converts each Color Dynamics colour after `color` and `background` are mixed and
    /// jittered as picked. Never persisted in a brush preset or exposed as a user setting.
    #[doc(hidden)]
    #[serde(skip)]
    #[plain_data(assume = "a pure conversion that captures only immutable values, set once per stroke")]
    pub target_color: Option<TargetColor>,
    /// Transient: the stored value a colour takes, as equal R, G and B, for a stroke on one component of a Lab
    /// or CMYK layer: no RGB colour gives those levels (#28557). See [`Self::stored_level`].
    #[doc(hidden)]
    #[serde(skip)]
    #[plain_data(assume = "a pure conversion that captures only immutable values, set once per stroke")]
    pub component_level: Option<TargetColor>,
    /// Erase instead of paint.
    pub erase: bool,
    /// Paint beneath existing pixels; opaque pixels and transparency-locked layers are unchanged.
    pub behind: bool,
    /// Brush blend mode (Normal, Multiply, Dissolve…).
    #[plain_data(assume = "a fieldless enum of blend modes")]
    pub mode: BlendMode,
    // --- Brush Tip Shape ---
    /// Tracked on its own, so a reader that shows the tip (a picker's tip picture) knows by its revision whether the
    /// tip changed, without comparing bitmaps. `tools.setBrush` keeps the tip's revision when it leaves the tip as it
    /// is.
    pub tip: Tracked<TipShape>,
    /// The sampled tip's own name (built-in sampled tip, defined brush, or imported tip), kept
    /// apart from [`BrushPreset::name`] so user presets preserve the tip's name (#20184). `None`
    /// for computed round tips (named from hardness) and unnamed sampled tips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_name: Option<String>,
    /// Degrees, counter-clockwise.
    pub angle: f32,
    /// 0..1 (1 = circle).
    pub roundness: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Pencil: no anti-aliasing (coverage is 0 or 1).
    pub aliased: bool,
    /// With `aliased`, a square tip: every pixel of the dab's whole-pixel square
    /// ([`crate::grid_square`]), whatever its angle or roundness. The Eraser's Block mode.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub square: bool,
    /// Transient: this brush is the Eraser's Block, set only where that brush is built. Only the Block may keep a
    /// square smaller than a pixel; any other tip, a square one too, is raised to the minimums (#28498).
    /// Never persisted in a brush preset or exposed as a user setting.
    #[doc(hidden)]
    #[serde(skip)]
    pub block: bool,
    /// Opacity works as a 50 % switch: a pixel whose coverage × opacity × selection is below
    /// 0.5 is left alone, from 0.5 up it takes the whole brush colour. Set for the Pencil and
    /// the Brush in Indexed Color and Bitmap documents (#17557, #19259).
    #[serde(skip)]
    pub threshold_opacity: bool,
    /// This opacity × selection works as a 50 % switch: below 0.5 a pixel is left alone, from 0.5
    /// up it paints by its coverage alone, as at full opacity without a selection. `opacity` itself
    /// is then 1, so the dabs take their full-opacity shape. Set for the Brush tips
    /// `threshold_opacity` leaves out and for the Eraser in Indexed Color documents (#27097).
    #[serde(skip)]
    pub threshold_selection: Option<f32>,
    /// Pixels the stroke covers fully in Normal mode take [`photocraft_color::lab8`]'s stored levels in an 8-bit Lab
    /// target (#28550). Set for the Pencil; the other tools were not measured.
    #[serde(skip)]
    pub lab8_levels: bool,
    /// Multiply blends the stored values of a CMYK or Lab target instead of going through RGB (#28564). Set for the
    /// Pencil in 8 and 16 bit, on the composite and on targeted colour channels (#32735); the rest was not measured.
    #[serde(skip)]
    pub native_multiply: bool,
    /// Transient: the view's rotation in degrees, clockwise on the screen, when the stroke was pressed. A tip that keeps
    /// its angle on the screen ([`Self::follows_screen`]) is turned by it (#28481).
    /// Never persisted in a brush preset or exposed as a user setting.
    #[doc(hidden)]
    #[serde(skip)]
    pub view_angle: f32,
    // --- dynamics sections ---
    pub shape_dynamics: ShapeDynamics,
    pub scattering: Scattering,
    pub texture: Texture,
    pub dual_brush: DualBrush,
    pub color_dynamics: ColorDynamics,
    pub transfer: Transfer,
    pub pose: Pose,
    /// Add grain to the soft parts of the tip.
    pub noise: bool,
    /// Watercolour look: lighter interior, darker rims; overlapping dabs don't build up.
    pub wet_edges: bool,
    /// Airbrush: keep depositing dabs over time while the pointer lingers.
    pub build_up: bool,
    /// Build-up rate in dabs per second.
    pub build_up_rate: f32,
    pub smoothing: Smoothing,
    /// Keep the current texture (pattern + scale) when switching to another textured preset.
    pub protect_texture: bool,
    /// Sections whose settings stay when another preset is picked (tool state, like Photoshop's locks).
    pub locks: SectionLocks,
    /// Mixer Brush options (Wet, Load, Mix, Flow, Sample All Layers) used by `paint.mixerBrush`.
    pub mixer: MixerSettings,
    /// Random seed for jitters (commands derive it from the stroke when not given), so strokes replay.
    pub seed: u64,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            size: 20.0,
            hardness: 1.0,
            spacing: 0.1,
            spacing_enabled: true,
            opacity: 1.0,
            flow: 1.0,
            // Off, as the reference application leaves it after Reset Tool (#11809).
            pressure_size: false,
            pencil_pressure_floor_disabled: false,
            pencil_rim_hardness: None,
            pressure_opacity: false,
            color: [0.0, 0.0, 0.0, 1.0],
            color_cmyk: None,
            color_lab: None,
            background: [1.0, 1.0, 1.0, 1.0],
            target_color: None,
            component_level: None,
            erase: false,
            behind: false,
            mode: BlendMode::Normal,
            tip: Tracked::new(TipShape::Round),
            tip_name: None,
            angle: 0.0,
            roundness: 1.0,
            flip_x: false,
            flip_y: false,
            aliased: false,
            square: false,
            block: false,
            threshold_opacity: false,
            threshold_selection: None,
            lab8_levels: false,
            native_multiply: false,
            view_angle: 0.0,
            shape_dynamics: ShapeDynamics::default(),
            scattering: Scattering::default(),
            texture: Texture::default(),
            dual_brush: DualBrush::default(),
            color_dynamics: ColorDynamics::default(),
            transfer: Transfer::default(),
            pose: Pose::default(),
            noise: false,
            wet_edges: false,
            build_up: false,
            // About ten dabs a second while held still, Photoshop's Airbrush rate (#11886).
            build_up_rate: 10.0,
            smoothing: Smoothing::default(),
            protect_texture: false,
            locks: SectionLocks::default(),
            mixer: MixerSettings::default(),
            seed: 0,
        }
    }
}

impl BrushSettings {
    /// Whether a `tip` of this roundness keeps its angle on the screen in a rotated view (#28481). A computed tip at
    /// exactly 100 % roundness stays with the document, and a tip that takes its angle from the stroke's direction
    /// stays along the stroke.
    pub fn follows_screen(tip: &TipShape, roundness: f32, dynamics: &ShapeDynamics) -> bool {
        let along_stroke = dynamics.enabled && matches!(dynamics.angle.control, Control::Direction | Control::InitialDirection);
        !(along_stroke || matches!(tip, TipShape::Round) && roundness >= 1.0)
    }

    /// `c` as the stroke's target takes it: converted by `target_color`, or unchanged without one.
    pub fn on_target(&self, c: [f32; 4]) -> [f32; 4] {
        self.target_color.as_ref().map_or(c, |t| t.apply(c))
    }

    /// The value (0..1) every colour component stores for `c` instead of its own, with `component_level` set and
    /// a mode that mixes stored values (Normal, Dissolve, Behind, and Multiply with `native_multiply`). The other
    /// modes blend through RGB and take `c`.
    pub fn stored_level(&self, c: [f32; 4]) -> Option<f32> {
        let native = matches!(self.mode, BlendMode::Normal | BlendMode::Dissolve) || (self.native_multiply && self.mode == BlendMode::Multiply);
        let level = self.component_level.as_ref().filter(|_| native)?;
        Some(level.apply(c)[0])
    }

    /// The Lab samples (0..1) a Lab target takes for the straight RGB colour `rgb`, when that is the colour
    /// `color_lab` was picked as.
    pub fn picked_lab_samples(&self, rgb: [f32; 3]) -> Option<[f32; 3]> {
        let (_, [l, a, b]) = self.color_lab.filter(|(picked, _)| *picked == rgb)?;
        Some([l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0])
    }

    /// The brush tip's own name, apart from any preset name (#20184).
    ///
    /// Computed tips are Hard (hardness >= 50 %) or Soft, and Round or, below full roundness,
    /// Elliptical (#25427). Sampled tips return their recorded tip name, or `"Sampled Brush"` when
    /// unnamed.
    pub fn tip_display_name(&self) -> &str {
        match &*self.tip {
            TipShape::Round => match (self.hardness >= 0.5, self.roundness < 1.0) {
                (true, false) => "Hard Round",
                (true, true) => "Hard Elliptical",
                (false, false) => "Soft Round",
                (false, true) => "Soft Elliptical",
            },
            TipShape::Bristle(t) => t.shape.label(),
            TipShape::Sampled(_) | TipShape::Stored(_) => self.tip_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Sampled Brush"),
        }
    }

    /// Forget the tip's name once a patch gave the brush another tip without one (`replaced`). A
    /// computed tip never keeps a name: it goes by its settings.
    pub fn drop_stale_tip_name(&mut self, replaced: bool) {
        if replaced || self.tip.bitmap().is_none() {
            self.tip_name = None;
        }
    }

    /// Resize the primary tip and keep an enabled Dual Brush tip at the same relative size.
    /// An explicit Dual Brush size edit should bypass this and retain the requested diameter.
    ///
    /// As in Photoshop, the dual diameter is multiplied by the size ratio unrounded and only capped
    /// at the top ([`MAX_BRUSH_SIZE`]): a 100 px brush with a 20 px dual tip shrunk to 1 px has a
    /// 0.2 px dual tip and grows back to exactly 20 px. A sub-pixel floor here would lose the
    /// proportion on the way back up (#4809); rendering bounds the diameter itself
    /// ([`Self::bounded_for_render`]).
    pub fn resize_with_dual_brush(&mut self, new_size: f32) {
        if self.dual_brush.enabled && self.size.is_finite() && self.size > 0.0 && new_size.is_finite() && new_size > 0.0 {
            let scaled = self.dual_brush.size * (new_size / self.size);
            // NaN fails the comparison; infinity is capped.
            if scaled > 0.0 {
                self.dual_brush.size = scaled.min(MAX_BRUSH_SIZE);
            }
        }
        self.size = new_size;
    }

    /// Brings a bristle tip's size and settings to the closest values it takes. A size no brush takes is left for the
    /// caller to refuse; other tips are unchanged.
    pub fn fit_to_tip(&mut self) {
        let Some(tip) = self.tip.bristles().copied() else { return };
        // Written only when it changes: the tip's revision tells its readers so.
        if tip.clamped() != tip {
            *self.tip = TipShape::Bristle(tip.clamped());
        }
        // The Angle's range is -180..180 degrees: a larger value (an imported one that overflowed to infinity too) is
        // the closest end, so the saved brush stays readable as JSON. NaN has no closest end and becomes 0.
        self.angle = if self.angle.is_nan() { 0.0 } else { self.angle.clamp(-180.0, 180.0) };
        let fitted = self.fit_size(self.size);
        if fitted != self.size {
            self.resize_with_dual_brush(fitted);
        }
    }

    /// `size` as far as this brush's tip takes it: a bristle tip's largest diameter for a size
    /// above it. A size no brush takes, and any size of another tip, is returned as it is.
    /// Resizing to this, not to the requested size and then fitting, keeps the Dual Brush
    /// proportion: scaling up may cap it, and a second scaling down can't recover that.
    pub fn fit_size(&self, size: f32) -> f32 {
        if self.tip.bristles().is_some() && size > MAX_BRISTLE_SIZE && size <= MAX_BRUSH_SIZE { MAX_BRISTLE_SIZE } else { size }
    }

    /// Whether this is the Eraser's Block (marked by `block`, not guessed from its shape) above 1600 % zoom: a square
    /// smaller than a document pixel, which keeps its size where every other tip, a square one too, is at least a
    /// pixel wide (#28498).
    pub(crate) fn block_below_a_pixel(&self) -> bool {
        self.block && self.aliased && self.square && self.size < 1.0
    }

    /// Copy the settings with the primary and dual diameters and Scatter amounts constrained for
    /// rasterization.
    ///
    /// Engine commands reject out-of-range values; this is a final guard for direct users of the
    /// infallible paint API, which must not turn malformed brush dimensions into giant allocations,
    /// nor a huge Scatter amount into non-finite dab centres (#977).
    pub fn bounded_for_render(&self) -> Self {
        let safe_size = |size: f32| {
            if size.is_finite() { size.clamp(0.5, MAX_BRUSH_SIZE) } else { 0.5 }
        };
        // NaN scatters nothing (as before: it never passed the `> 0` check); infinity is the maximum.
        let safe_scatter = |amount: f32| if amount.is_nan() { 0.0 } else { amount.clamp(0.0, MAX_SCATTER) };
        let mut brush = self.clone();
        brush.size = if self.block_below_a_pixel() { self.size.max(crate::render::MIN_BLOCK_EDGE) } else { safe_size(brush.size) };
        brush.dual_brush.size = safe_size(brush.dual_brush.size);
        brush.fit_to_tip();
        if brush.tip.bristles().is_some() {
            (brush.roundness, brush.flip_x, brush.flip_y) = (1.0, false, false);
        }
        brush.scattering.scatter.jitter = safe_scatter(brush.scattering.scatter.jitter);
        brush.dual_brush.scatter = safe_scatter(brush.dual_brush.scatter);
        // A NaN here would paint fully opaque (`f32::min` returns the other operand) or not at all;
        // it falls back to the default (the values of `BrushSettings::default` and `DualBrush::default`). Every other value, infinities included, is left to the clamps downstream.
        let nan_or = |v: f32, d: f32| if v.is_nan() { d } else { v };
        brush.opacity = nan_or(brush.opacity, 1.0);
        brush.flow = nan_or(brush.flow, 1.0);
        brush.hardness = nan_or(brush.hardness, 1.0);
        brush.spacing = nan_or(brush.spacing, 0.1);
        brush.dual_brush.hardness = nan_or(brush.dual_brush.hardness, 1.0);
        brush.dual_brush.spacing = nan_or(brush.dual_brush.spacing, 0.25);
        brush
    }

    /// This brush (a preset) picked while `current` is the tool's brush: Smoothing is a tool
    /// option, so it stays the tool's ([`BrushPreset::picked_over`] restores a captured amount). A
    /// protected texture stays too, and so does every section `current` has locked (the locks
    /// themselves are tool state and carry over).
    pub fn picked_over(self, current: &BrushSettings) -> Self {
        let mut b = self.with_protected_texture(current);
        b.smoothing = current.smoothing.clone();
        let l = &current.locks;
        if l.shape_dynamics {
            b.shape_dynamics = current.shape_dynamics.clone();
        }
        if l.scattering {
            b.scattering = current.scattering.clone();
        }
        if l.texture {
            b.texture = current.texture.clone();
        }
        if l.dual_brush {
            b.dual_brush = current.dual_brush.clone();
        }
        if l.color_dynamics {
            b.color_dynamics = current.color_dynamics.clone();
        }
        if l.transfer {
            b.transfer = current.transfer.clone();
        }
        if l.pose {
            b.pose = current.pose.clone();
        }
        if l.noise {
            b.noise = current.noise;
        }
        if l.wet_edges {
            b.wet_edges = current.wet_edges;
        }
        if l.build_up {
            b.build_up = current.build_up;
            b.build_up_rate = current.build_up_rate;
        }
        if l.protect_texture {
            b.protect_texture = current.protect_texture;
        }
        b.locks = current.locks.clone();
        b
    }

    /// Apply Protect Texture: if `current` protects its texture, a newly chosen brush with a texture
    /// keeps `current`'s pattern and scale.
    pub fn with_protected_texture(mut self, current: &BrushSettings) -> Self {
        if current.protect_texture && current.texture.enabled && self.texture.enabled {
            self.texture.pattern = current.texture.pattern.clone();
            self.texture.pattern_id = current.texture.pattern_id.clone();
            self.texture.scale = current.texture.scale;
            self.protect_texture = true;
        }
        self
    }
}

/// Keeps the pre-#12169 rate of 20 dabs per second for a saved Airbrush preset with no rate.
pub fn deserialize_preset_brush<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BrushSettings, D::Error> {
    fn present_build_up_rate<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
        f32::deserialize(d).map(Some)
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SavedBrush {
        #[serde(default, deserialize_with = "present_build_up_rate")]
        build_up_rate: Option<f32>,
        #[serde(flatten)]
        brush: BrushSettings,
    }

    let SavedBrush { mut brush, build_up_rate } = SavedBrush::deserialize(d)?;
    if let Some(rate) = build_up_rate {
        brush.build_up_rate = rate;
    } else if brush.build_up {
        brush.build_up_rate = 20.0;
    }
    Ok(brush)
}

/// A named brush preset (session tool state; serde round-trips).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct BrushPreset {
    pub name: String,
    #[serde(deserialize_with = "deserialize_preset_brush")]
    pub brush: BrushSettings,
    /// Shipped with PhotoCraft (built-ins can be deleted from a session but are regenerated on reset).
    #[serde(default)]
    pub builtin: bool,
    /// Preset group (folder) in the Brushes panel, e.g. "General" or an imported file's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// Folders inside `group`, outermost first (empty = directly in the group), like the nested
    /// folders of Photoshop's Brushes panel; e.g. an imported `.abr` file's own folders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder: Vec<String>,
    /// What picking the preset brings besides the tip and its sections: the New Brush Preset
    /// dialog's boxes.
    #[serde(default, skip_serializing_if = "PresetCaptures::is_default")]
    pub captures: PresetCaptures,
}

/// The Eraser mode a brush preset can keep. Block paints no brush tip, so no preset is made in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum PresetEraserMode {
    Brush,
    Pencil,
}

impl PresetEraserMode {
    /// The mode called `name` in the Eraser's options, `None` for Block and anything else.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "brush" => Some(Self::Brush),
            "pencil" => Some(Self::Pencil),
            _ => None,
        }
    }

    /// The mode's name in the Eraser's options.
    pub fn name(self) -> &'static str {
        match self {
            Self::Brush => "brush",
            Self::Pencil => "pencil",
        }
    }
}

/// The New Brush Preset dialog's boxes, kept with the preset. The default is a preset made
/// without capture metadata (an older save or the existing scripted save default): picking it
/// brings its size and tool settings, as it always did, and leaves the foreground colour alone.
/// Built-ins and imports without tool options explicitly opt out of tool settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct PresetCaptures {
    /// Capture Brush Size in Preset. Off: picking the preset keeps the tool's size.
    pub size: bool,
    /// Include Tool Settings: the options bar's mode, opacity, flow, Smoothing amount and pressure
    /// buttons. Off: picking the preset keeps the tool's.
    pub tool_settings: bool,
    /// Include Color: picking the preset sets the foreground colour to the brush's `color`.
    pub color: bool,
    /// Include Pattern: the id of the library pattern the Pattern Stamp had when the preset was made. Picking the
    /// preset with that tool makes it the tool's pattern again (#28230); `None` keeps the tool's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// The Eraser's mode when the preset was made with that tool and Include Tool Settings. Picking the preset with
    /// the Eraser sets it again (#28241); `None` keeps the tool's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eraser_mode: Option<PresetEraserMode>,
}

impl Default for PresetCaptures {
    fn default() -> Self {
        Self { size: true, tool_settings: true, color: false, pattern: None, eraser_mode: None }
    }
}

impl PresetCaptures {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl BrushPreset {
    /// The tool's brush once this preset is picked while `current` is the tool's brush: the
    /// preset's brush ([`BrushSettings::picked_over`]), with the size and tool settings it didn't
    /// capture left as they were.
    pub fn picked_over(&self, current: &BrushSettings) -> BrushSettings {
        let mut b = self.brush.clone();
        // A bristle preset keeps the tool's size, as far as its tip goes (measured, #28359).
        if !self.captures.size || b.tip.bristles().is_some() {
            b.resize_with_dual_brush(current.size.min(b.tip.max_size()));
        }
        // Copy the locked Dual Brush after scaling the preset's own tip.
        let mut b = b.picked_over(current);
        if !self.captures.tool_settings {
            b.keep_tool_settings(current);
        } else if !current.locks.smoothing {
            // Only the amount comes back; the other Smoothing options stay the tool's (#28235).
            b.smoothing.amount = self.brush.smoothing.amount;
        }
        b
    }
}

impl BrushSettings {
    /// Takes the options bar's tool settings from `current`: Mode, Opacity, Flow and the two
    /// pressure toggles. A preset that doesn't capture tool settings leaves these as they were.
    pub fn keep_tool_settings(&mut self, current: &BrushSettings) {
        self.mode = current.mode;
        self.opacity = current.opacity;
        self.flow = current.flow;
        self.pressure_size = current.pressure_size;
        self.pressure_opacity = current.pressure_opacity;
    }
}

#[cfg(test)]
#[path = "brush_preset_keeps_tool_options_tests.rs"]
mod brush_preset_keeps_tool_options_tests;

#[cfg(test)]
#[path = "brush_bristle_tip_tests.rs"]
mod brush_bristle_tip_tests;

#[cfg(test)]
#[path = "brush_preset_smoothing_tests.rs"]
mod brush_preset_smoothing_tests;
