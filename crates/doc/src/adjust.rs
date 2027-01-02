//! Adjustment parameters (data only). Evaluation lives in `photocraft-compose`.

use photocraft_color::{ColorMode, SampleType};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct CurvePoint {
    pub input: f32,
    pub output: f32,
}

/// Whether `points` is the straight 0→0, 1→1 line (or too short to be a curve).
pub fn is_identity_curve(points: &[CurvePoint]) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return true;
    };
    if points.len() < 2 {
        return true;
    }
    first.input == 0.0 && last.input == 1.0 && points.iter().all(|p| p.input == p.output) && points.windows(2).all(|w| w[0].input < w[1].input)
}

/// Whether `points` is just the two end points 0→0 and 1→1 (or too short to be a curve). Unlike
/// [`is_identity_curve`], a diagonal curve with intermediate anchors is not one: code that drops a
/// curve record as "default" uses this so the user's anchors are kept.
pub fn is_endpoint_line(points: &[CurvePoint]) -> bool {
    match points {
        [a, b] => a.input == 0.0 && a.output == 0.0 && b.input == 1.0 && b.output == 1.0,
        p => p.len() < 2,
    }
}

/// A 3D LUT file format (Photoshop's `LUTFormat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum LutFormat {
    #[serde(rename = "cube")]
    Cube,
    #[serde(rename = "3dl")]
    ThreeDl,
    #[serde(rename = "look")]
    Look,
}

/// A Color Lookup's LUT file as loaded: its format and bytes, and for a 3D `.cube` the Data Order and Table Order it
/// was read in (the table holds the file in those orders; the bytes stay as loaded).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct LutSource {
    pub format: LutFormat,
    pub bytes: Arc<Vec<u8>>,
    /// Data Order BGR: each line of the file read as blue, green, red.
    #[serde(default)]
    pub data_order_bgr: bool,
    /// Table Order RGB: the red index the slowest-changing one, not the standard fastest.
    #[serde(default)]
    pub table_order_rgb: bool,
}

/// Entries in a pencil-drawn Curves map (one per 8-bit level, as in PSD `curv` maps).
pub const CURVE_MAP_LEN: usize = 256;

/// A pencil-mode curve from its map: `outputs[k]` (0..=1) is the output at input `k / 255`.
/// Missing entries repeat the last one; extra entries are ignored.
pub fn curve_map(outputs: &[f32]) -> Vec<CurvePoint> {
    let last = (CURVE_MAP_LEN - 1) as f32;
    let mut prev = 0.0;
    (0..CURVE_MAP_LEN)
        .map(|k| {
            let out = outputs.get(k).copied().filter(|v| v.is_finite()).map_or(prev, |v| v.clamp(0.0, 1.0));
            prev = out;
            CurvePoint { input: k as f32 / last, output: out }
        })
        .collect()
}

/// The [`CURVE_MAP_LEN`] outputs (0..=1) of `points` read as a pencil-mode curve: straight
/// segments between the points, constant outside the first/last (identity without two points).
pub fn curve_map_outputs(points: &[CurvePoint]) -> Vec<f32> {
    let mut pts: Vec<(f32, f32)> = points.iter().filter(|p| p.input.is_finite() && p.output.is_finite()).map(|p| (p.input, p.output)).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let last = (CURVE_MAP_LEN - 1) as f32;
    (0..CURVE_MAP_LEN)
        .map(|k| {
            let x = k as f32 / last;
            let y = match (pts.first(), pts.last()) {
                (Some(a), Some(b)) if pts.len() >= 2 => {
                    if x <= a.0 {
                        a.1
                    } else if x >= b.0 {
                        b.1
                    } else {
                        let i = pts.partition_point(|p| p.0 < x);
                        match (pts.get(i.wrapping_sub(1)), pts.get(i)) {
                            (Some(p0), Some(p1)) if p1.0 > p0.0 => p0.1 + (p1.1 - p0.1) * (x - p0.0) / (p1.0 - p0.0),
                            (_, Some(p1)) => p1.1,
                            _ => b.1,
                        }
                    }
                }
                _ => x,
            };
            y.clamp(0.0, 1.0)
        })
        .collect()
}

/// Number of values in the table of a `size`³ Color Lookup (`size³ × 3`). `None` for a size
/// below 2 or one whose table length overflows: a stored document's size is untrusted.
pub fn lut3d_len(size: u32) -> Option<usize> {
    if size < 2 {
        return None;
    }
    usize::try_from(size).ok()?.checked_pow(3)?.checked_mul(3)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct LevelsChannel {
    pub in_black: f32,
    pub in_white: f32,
    pub gamma: f32,
    pub out_black: f32,
    pub out_white: f32,
}

impl Default for LevelsChannel {
    fn default() -> Self {
        Self { in_black: 0.0, in_white: 1.0, gamma: 1.0, out_black: 0.0, out_white: 1.0 }
    }
}

/// Which document channels the per-channel records of Levels and Curves address. Compositing
/// happens in display RGB; `Cmyk` and `Lab` records are applied to the pixel converted into that
/// space (the same conversions the document's surfaces use), so ink and Lab channel edits behave
/// like Photoshop's in CMYK and Lab documents. Grayscale documents use `Rgb` with the master record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum ToneSpace {
    /// `per_channel` = red, green, blue.
    #[default]
    Rgb,
    /// `per_channel` = cyan, magenta, yellow plus `black`; values are channel brightness
    /// (1 - ink), and the master record applies to all four inks.
    Cmyk,
    /// `per_channel` = lightness, a, b (stored 0..=1 like Lab surfaces); there is no composite
    /// record in Lab, so the master is ignored.
    Lab,
}

/// One of Hue/Saturation's six colour ranges (reds, yellows, greens, cyans, blues, magentas).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct HueRange {
    /// Hue shift in degrees (-180..=180).
    pub hue: f32,
    /// Saturation change in percent (-100..=100).
    pub saturation: f32,
    /// Lightness change in percent (-100..=100).
    pub lightness: f32,
    /// Hue degrees where the range starts fading in, is fully on, starts fading out and ends
    /// (Photoshop's four range sliders). May wrap past 0/360.
    pub bounds: [f32; 4],
}

impl HueRange {
    /// The neutral range `i` (0 = reds … 5 = magentas) with Photoshop's default extent: fully on
    /// for 30° around its centre, fading over 30° each side.
    pub fn neutral(i: usize) -> Self {
        let c = 60.0 * i as f32;
        Self { hue: 0.0, saturation: 0.0, lightness: 0.0, bounds: [c - 45.0, c - 15.0, c + 15.0, c + 45.0] }
    }

    pub fn defaults() -> [HueRange; 6] {
        std::array::from_fn(Self::neutral)
    }

    /// The canonical form of four range sliders: increasing, within one turn, centre in
    /// -30..330 (so the default reds are -45, -15, 15, 45 whichever way they were written).
    pub fn canonical_bounds(b: [f32; 4]) -> [f32; 4] {
        if b.iter().any(|v| !v.is_finite()) {
            return [-45.0, -15.0, 15.0, 45.0];
        }
        let mut out = [b[0]; 4];
        for k in 1..4 {
            out[k] = (out[k - 1] + (b[k] - out[k - 1]).rem_euclid(360.0)).min(out[0] + 359.0);
        }
        let centre = (out[1] + out[2]) / 2.0;
        let shift = (centre + 30.0).rem_euclid(360.0) - 30.0 - centre;
        out.map(|v| v + shift)
    }

    pub fn is_neutral(&self) -> bool {
        self.hue == 0.0 && self.saturation == 0.0 && self.lightness == 0.0
    }

    /// How much a pixel of hue `deg` (degrees) belongs to this range, 0..=1, on the sliders' own
    /// ramp: depths other than 8 bits, where the reference's edges were not measured (#14744).
    pub fn weight(&self, deg: f32) -> f32 {
        let [a, b, c, d] = self.bounds;
        // Measure from the range's start so wrap-around ranges (reds) work.
        let rel = |x: f32| if x.is_finite() { (x - a).rem_euclid(360.0) } else { 0.0 };
        let b = rel(b);
        let c = rel(c).max(b);
        let d = rel(d).max(c);
        let h = rel(deg);
        if h <= b {
            if b <= 0.0 { 1.0 } else { h / b }
        } else if h <= c {
            1.0
        } else if h <= d {
            if d <= c { 1.0 } else { (d - h) / (d - c) }
        } else {
            0.0
        }
    }

    /// [`Self::weight`] in an 8-bit document, where the reference application fades in 0.85° and
    /// out 0.08° later than the sliders say (#14744): the default reds give 0.14 at hue 320.24 and
    /// 0.84 at hue 20, and the hard-edged 345/345/15/15 takes hue 15.06 in full but leaves 344.94
    /// alone.
    pub fn weight_8bit(&self, deg: f32) -> f32 {
        let [a, b, c, d] = self.bounds;
        // Measure from the range's start so wrap-around ranges (reds) work.
        let rel = |x: f32| if x.is_finite() { (x - a).rem_euclid(360.0) } else { 0.0 };
        let b = rel(b);
        let c = rel(c).max(b);
        let d = rel(d).max(c);
        // Narrower than the lag between fade-in and fade-out, the shifted edges would cross and
        // take no hue at all; such a range (a dragged handle can make one) keeps the sliders' ramp.
        if d < FADE_IN_LAG - FADE_OUT_LAG {
            return self.weight(deg);
        }
        let (up, down) = (rel(deg - FADE_IN_LAG), rel(deg - FADE_OUT_LAG));
        let rise = if up > d {
            0.0
        } else if up >= b {
            1.0
        } else {
            up / b
        };
        let fall = if down <= c {
            1.0
        } else if down <= d {
            (d - down) / (d - c)
        } else {
            0.0
        };
        rise.min(fall)
    }

    /// The middle, in degrees, of the hues a range with two hard edges takes in an 8-bit document
    /// ([`Self::weight_8bit`]); `None` when an edge fades or the range is a single hue. The tables
    /// sample hues in steps, and such a range can be narrower than one.
    pub fn hard_middle_8bit(&self) -> Option<f32> {
        let [a, b, c, d] = self.bounds;
        let width = (d - a).rem_euclid(360.0);
        if a != b || c != d || width == 0.0 {
            return None;
        }
        // Narrow ranges keep the sliders' own edges, as in `weight_8bit`.
        let lag = if width < FADE_IN_LAG - FADE_OUT_LAG { 0.0 } else { (FADE_IN_LAG + FADE_OUT_LAG) / 2.0 };
        Some(a + width / 2.0 + lag)
    }
}

/// Degrees the reference application's range fade-in and fade-out sit past the sliders.
const FADE_IN_LAG: f32 = 0.85;
const FADE_OUT_LAG: f32 = 0.08;

/// A Vibrance saved before Use Legacy existed used the older method (#18837).
fn legacy_vibrance() -> bool {
    true
}

fn default_hue_ranges() -> [HueRange; 6] {
    HueRange::defaults()
}

/// Hue/Saturation's Colorize hue / saturation / lightness while it was never set (what Photoshop
/// writes into `hue2`'s colorize slot).
pub const HUE_SATURATION_COLORIZE_DEFAULTS: [f32; 3] = [30.0, 25.0, 0.0];
/// Hue/Saturation's master hue / saturation / lightness while it was never set.
pub const HUE_SATURATION_MASTER_DEFAULTS: [f32; 3] = [0.0; 3];

/// A gradient as Photoshop's Gradient Editor holds it (#8351): a few colour stops, a midpoint
/// on each segment, Smoothness and the interpolation method, which renderers bake into dense
/// linear stops.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct GradientSource {
    /// Colour stops (location 0..1, sRGB), in location order.
    pub stops: Vec<(f32, [f32; 3])>,
    /// Where each segment's halfway colour sits, as a fraction of it (0.5 = the middle): one per
    /// segment, `stops.len() - 1`.
    pub midpoints: Vec<f32>,
    /// Photoshop's Smoothness, 0..1.
    pub smoothness: f32,
    /// `classic`, `perceptual`, `linear` or `smooth`.
    pub method: String,
}

/// Photoshop adjustment layers (Layer → New Adjustment Layer).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub enum Adjustment {
    BrightnessContrast {
        brightness: f32,
        contrast: f32,
        legacy: bool,
    },
    /// Light (#6543): the Brightness/Contrast layer in its newest version, for 8 and 16-bit RGB
    /// documents ([`Self::holds_light`]). `exposure` is in stops, -5..=5; the others run from -100
    /// to 100. All 0 changes nothing. All but Exposure, Blacks and a lowered Whites follow the
    /// whole image beneath the layer (`photocraft_compose::adjust::whole_image`).
    Light {
        exposure: f32,
        contrast: f32,
        highlights: f32,
        shadows: f32,
        whites: f32,
        blacks: f32,
    },
    /// R, G, B (or the channels `space` names) first, then the master (composite) record.
    /// In CMYK this also applies to `black`; in Lab the master is ignored.
    Levels {
        master: LevelsChannel,
        per_channel: [LevelsChannel; 3],
        #[serde(default)]
        space: ToneSpace,
        /// The black ink channel when `space` is [`ToneSpace::Cmyk`].
        #[serde(default)]
        black: LevelsChannel,
    },
    /// R, G, B curves (or the channels `space` names) first, then the master (composite) curve.
    /// In CMYK this also applies to `black`; in Lab the master is ignored.
    Curves {
        master: Vec<CurvePoint>,
        per_channel: [Vec<CurvePoint>; 3],
        #[serde(default)]
        space: ToneSpace,
        /// The black ink curve when `space` is [`ToneSpace::Cmyk`] (empty = identity).
        #[serde(default)]
        black: Vec<CurvePoint>,
        /// Drawn with the pencil (Photoshop's "Draw to modify the curve", PSD `curv` map form):
        /// every curve is a [`CURVE_MAP_LEN`]-entry map (see [`curve_map`]) evaluated
        /// piecewise-linearly instead of a spline through its points.
        #[serde(default)]
        pencil: bool,
    },
    Exposure {
        exposure: f32,
        offset: f32,
        gamma: f32,
    },
    Vibrance {
        vibrance: f32,
        saturation: f32,
        /// Color Temperature, −100..100 (0 = none) (#18836). Documents saved before this field load it as 0.
        #[serde(default)]
        temperature: f32,
        /// Color Tint, −100..100 (positive toward magenta) (#18836). Loads as 0 when absent.
        #[serde(default)]
        tint: f32,
        /// Use Legacy (#18837): Vibrance and Saturation use the older method of the reference
        /// application (also Image › Adjustments › Vibrance's) instead of its current one. New
        /// layers start with it off; documents saved before this field load it on, so they keep
        /// their look.
        #[serde(default = "legacy_vibrance")]
        use_legacy: bool,
    },
    /// The active hue / saturation / lightness (master, or the Colorize colour when `colorize`)
    /// plus six hue ranges.
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
        colorize: bool,
        #[serde(default = "default_hue_ranges")]
        ranges: [HueRange; 6],
        /// The other hue / saturation / lightness set, kept while it is not shown: the Colorize
        /// values when `colorize` is off, the master values when it is on (PSD `hue2` stores
        /// both). `None` is that set at its defaults (colorize 30 / 25 / 0, master 0 / 0 / 0);
        /// files from before the field load as `None`. Rendering reads only the active set.
        #[serde(default)]
        inactive: Option<[f32; 3]>,
    },
    ColorBalance {
        shadows: [f32; 3],
        midtones: [f32; 3],
        highlights: [f32; 3],
        preserve_luminosity: bool,
    },
    BlackWhite {
        weights: [f32; 6],
        tint: Option<[f32; 3]>,
    },
    PhotoFilter {
        color: [f32; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    /// `matrix`: one row per RGB output (red, green, blue), each `[red, green, blue, constant]`
    /// as fractions (1 = 100 %); with `monochrome` the first row is the gray mix.
    ChannelMixer {
        matrix: [[f32; 4]; 3],
        monochrome: bool,
        /// A CMYK document's mixer (Photoshop's Cyan, Magenta, Yellow and Black outputs): one row
        /// per output, each `[cyan, magenta, yellow, black, constant]`, evaluated on the ink
        /// amounts (0 none, 1 full; a positive constant adds ink). When set, `matrix` is unused;
        /// with `monochrome` the first row is the mix the black ink gets, and cyan, magenta and
        /// yellow are cleared. `.pcraft` files from builds before #8047 have no such field and
        /// load as `None`; those builds ignore it, so they reopen a CMYK mixer as `matrix`
        /// (identity) and drop the ink rows on their next save.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cmyk: Option<[[f32; 5]; 4]>,
    },
    /// A 3D LUT: `size`³ RGB triplets, red varying fastest (`((b·size + g)·size + r)·3`), in 0..=1.
    /// `lut` is None for a lookup Photoshop stores as an ICC profile (identity here).
    ColorLookup {
        name: String,
        lut: Option<Arc<Vec<f32>>>,
        size: u32,
        /// Tetrahedral instead of trilinear interpolation.
        #[serde(default)]
        tetrahedral: bool,
        /// Ordered dither of ±½ an 8-bit step to hide banding (Photoshop's "Dither").
        #[serde(default)]
        dither: bool,
        /// The LUT file `lut` was read from, embedded unchanged on PSD save as Photoshop does.
        /// None for a table made in PhotoCraft (a built-in look); a save also ignores it when
        /// it no longer parses to `lut`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<LutSource>,
    },
    Invert,
    Posterize {
        levels: u32,
    },
    Threshold {
        level: f32,
    },
    GradientMap {
        /// The gradient as rendered: linear sRGB stops.
        stops: Vec<(f32, [f32; 3])>,
        reverse: bool,
        /// Dither to hide banding: in 8-bit documents, position-hashed noise that grows with the
        /// gradient's slope (#14700); at other depths, and in 8-bit Lab and Grayscale documents
        /// (which map by lightness), an ordered dither of ±½ an 8-bit step.
        #[serde(default)]
        dither: bool,
        /// The gradient as Photoshop's Gradient Editor holds it, when the map has one (#8351):
        /// `stops` is it baked for rendering. The editor shows these stops, and a PSD save writes
        /// them, not the dense baked ones.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<GradientSource>,
    },
    /// Per range (reds, yellows, greens, cyans, blues, magentas, whites, neutrals, blacks) the
    /// cyan, magenta, yellow and black change in percent (-100..=100), as in Photoshop.
    SelectiveColor {
        relative: bool,
        adjustments: [[f32; 4]; 9],
    },
    /// Clarity and Dehaze (#22746), each -100..=100 (0 = none). Clarity raises (or, negative,
    /// lowers) local contrast in the midtones; Dehaze removes (or, negative, adds) haze. Unlike
    /// the other kinds a pixel's result reads other pixels: Clarity its neighbours, so the
    /// compositor renders a margin around every tile, and Dehaze the whole image's brightest
    /// colour (`photocraft_compose::adjust::spatial_reach`).
    ClarityDehaze {
        clarity: f32,
        dehaze: f32,
    },
    /// Monochrome film grain over what is below (#1748), keyed to the document pixel grid.
    /// Amount, Size and Roughness run from 0 to 100; Size scales with the canvas.
    Grain {
        #[serde(default = "grain_default_amount")]
        amount: f32,
        #[serde(default = "grain_default_size")]
        size: f32,
        #[serde(default = "grain_default_roughness")]
        roughness: f32,
        /// An unassigned seed renders as 0. An explicit 0 remains assigned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<i32>,
    },
    /// RAW Develop as an adjustment layer (#1755): the RAW Develop Filter's settings, applied to
    /// the composite below and editable later. Boxed: the settings are far larger than any other
    /// adjustment's.
    RawDevelop {
        #[plain_data(assume = "craft-imaging's RAW Develop settings: numbers, point curves as vectors and a fieldless enum")]
        settings: Box<craft::imaging::raw::RawDevelopSettings>,
    },
    /// A PSD adjustment we can't evaluate yet; preserved raw for round-trip, shared between
    /// document snapshots (#4535).
    Unsupported {
        psd_key: String,
        raw: std::sync::Arc<[u8]>,
    },
}

/// The neutral CMYK Channel Mixer: each ink from itself at 100 %, no constant.
pub const CMYK_MIXER_IDENTITY: [[f32; 5]; 4] = [[1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0, 0.0]];

impl Adjustment {
    pub fn label(&self) -> &str {
        match self {
            Adjustment::BrightnessContrast { .. } => "Brightness/Contrast",
            Adjustment::Light { .. } => "Light",
            Adjustment::Levels { .. } => "Levels",
            Adjustment::Curves { .. } => "Curves",
            Adjustment::Exposure { .. } => "Exposure",
            Adjustment::Vibrance { .. } => "Vibrance",
            Adjustment::HueSaturation { .. } => "Hue/Saturation",
            Adjustment::ColorBalance { .. } => "Color Balance",
            Adjustment::BlackWhite { .. } => "Black & White",
            Adjustment::PhotoFilter { .. } => "Photo Filter",
            Adjustment::ChannelMixer { .. } => "Channel Mixer",
            Adjustment::ColorLookup { .. } => "Color Lookup",
            Adjustment::Invert => "Invert",
            Adjustment::Posterize { .. } => "Posterize",
            Adjustment::Threshold { .. } => "Threshold",
            Adjustment::GradientMap { .. } => "Gradient Map",
            Adjustment::SelectiveColor { .. } => "Selective Color",
            Adjustment::ClarityDehaze { .. } => "Clarity and dehaze",
            Adjustment::Grain { .. } => "Grain",
            Adjustment::RawDevelop { .. } => "RAW Develop",
            Adjustment::Unsupported { .. } => "Adjustment",
        }
    }

    /// The name a new adjustment layer of this kind takes ("Color and vibrance 1") and the
    /// history state that makes it ("New Color and vibrance Layer"): the reference application
    /// calls the Vibrance layer Color and vibrance; every other kind uses [`Self::label`] (#17622).
    pub fn layer_label(&self) -> &str {
        match self {
            Adjustment::Vibrance { .. } => "Color and vibrance",
            other => other.label(),
        }
    }

    /// Whether a document of `mode` and `depth` holds Light layers: 8 and 16-bit RGB.
    pub fn holds_light(mode: ColorMode, depth: SampleType) -> bool {
        mode == ColorMode::Rgb && depth != SampleType::F32
    }

    /// The Brightness/Contrast layer a Light layer of this Contrast becomes in a document that does
    /// not hold Light: Contrast is kept, within that layer's range, and the other settings are dropped.
    pub fn light_as_brightness_contrast(contrast: f32) -> Self {
        Adjustment::BrightnessContrast { brightness: 0.0, contrast: contrast.clamp(-50.0, 100.0), legacy: false }
    }

    pub fn default_hue_saturation() -> Self {
        Adjustment::HueSaturation { hue: 0.0, saturation: 0.0, lightness: 0.0, colorize: false, ranges: HueRange::defaults(), inactive: None }
    }

    pub fn identity_curves() -> Self {
        let line = || vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }];
        Adjustment::Curves { master: line(), per_channel: [line(), line(), line()], space: ToneSpace::Rgb, black: Vec::new(), pencil: false }
    }

    pub fn identity_levels() -> Self {
        Adjustment::Levels { master: LevelsChannel::default(), per_channel: Default::default(), space: ToneSpace::Rgb, black: LevelsChannel::default() }
    }

    /// A new Grain layer's settings ([`GRAIN_DEFAULTS`]).
    pub fn default_grain() -> Self {
        let (amount, size, roughness) = GRAIN_DEFAULTS;
        Adjustment::Grain { amount, size, roughness, seed: None }
    }
}

/// A new Grain layer's Amount, Size and Roughness (percent); also what a `.pcraft`
/// Grain record without the field reads.
pub const GRAIN_DEFAULTS: (f32, f32, f32) = (0.0, 25.0, 50.0);

fn grain_default_amount() -> f32 {
    GRAIN_DEFAULTS.0
}

fn grain_default_size() -> f32 {
    GRAIN_DEFAULTS.1
}

fn grain_default_roughness() -> f32 {
    GRAIN_DEFAULTS.2
}

#[cfg(test)]
#[path = "adjust_hue_range_edges_tests.rs"]
mod hue_range_edges_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hue_range_weights() {
        let reds = HueRange::neutral(0);
        assert_eq!(reds.weight(0.0), 1.0);
        assert_eq!(reds.weight(350.0), 1.0);
        assert!((reds.weight(30.0) - 0.5).abs() < 1e-5);
        assert!((reds.weight(330.0) - 0.5).abs() < 1e-5);
        assert!((reds.weight_8bit(30.08) - 0.5).abs() < 1e-5);
        assert!((reds.weight_8bit(330.85) - 0.5).abs() < 1e-5);
        assert_eq!(reds.weight(60.0), 0.0);
        assert_eq!(reds.weight(180.0), 0.0);
        let blues = HueRange::neutral(4);
        assert_eq!(blues.weight(240.0), 1.0);
        assert_eq!(blues.weight(120.0), 0.0);
        // Degenerate bounds never divide by zero.
        let odd = HueRange { bounds: [10.0, 10.0, 10.0, 10.0], ..HueRange::neutral(0) };
        assert!(odd.weight(10.0).is_finite() && odd.weight(200.0).is_finite());
        let nan = HueRange { bounds: [f32::NAN; 4], ..HueRange::neutral(0) };
        assert!(nan.weight(10.0).is_finite());
    }

    #[test]
    fn old_files_get_neutral_new_fields() {
        let a: Adjustment = serde_json::from_str(r#"{"HueSaturation":{"hue":1.0,"saturation":2.0,"lightness":3.0,"colorize":false}}"#).unwrap();
        assert!(matches!(&a, Adjustment::HueSaturation { ranges, .. } if *ranges == HueRange::defaults()));
        assert!(matches!(&a, Adjustment::HueSaturation { inactive: None, .. }), "no second H/S/L set: that set is at its defaults");
        let c: Adjustment = serde_json::from_str(r#"{"Curves":{"master":[],"per_channel":[[],[],[]]}}"#).unwrap();
        assert!(matches!(c, Adjustment::Curves { space: ToneSpace::Rgb, pencil: false, .. }));
        let g: Adjustment = serde_json::from_str(r#"{"GradientMap":{"stops":[],"reverse":true}}"#).unwrap();
        assert!(matches!(g, Adjustment::GradientMap { dither: false, .. }));
        let grain: Adjustment = serde_json::from_str(r#"{"Grain":{}}"#).unwrap();
        assert_eq!(grain, Adjustment::default_grain());
    }

    #[test]
    fn lut3d_len_rejects_tiny_and_overflowing_sizes() {
        assert_eq!(lut3d_len(0), None);
        assert_eq!(lut3d_len(1), None);
        assert_eq!(lut3d_len(2), Some(24));
        assert_eq!(lut3d_len(33), Some(33 * 33 * 33 * 3));
        assert_eq!(lut3d_len(1 << 22), None, "(2²²)³ overflows a 64-bit length");
        assert_eq!(lut3d_len(u32::MAX), None);
    }

    #[test]
    fn is_identity_curve_recognizes_diagonal_intermediate_points() {
        let pt = |x: f32, y: f32| CurvePoint { input: x, output: y };
        assert!(is_identity_curve(&[]));
        assert!(is_identity_curve(&[pt(0.5, 0.5)]));
        assert!(is_identity_curve(&[pt(0.0, 0.0), pt(1.0, 1.0)]));
        assert!(is_identity_curve(&[pt(0.0, 0.0), pt(128.0 / 255.0, 128.0 / 255.0), pt(1.0, 1.0)]));
        assert!(is_identity_curve(&[pt(0.0, 0.0), pt(0.25, 0.25), pt(0.75, 0.75), pt(1.0, 1.0)]));

        assert!(!is_identity_curve(&[pt(0.0, 0.0), pt(0.5, 0.6), pt(1.0, 1.0)]));
        assert!(!is_identity_curve(&[pt(0.25, 0.25), pt(0.75, 0.75)]));
        assert!(!is_identity_curve(&[pt(1.0, 1.0), pt(0.0, 0.0)]));
        assert!(!is_identity_curve(&[pt(0.0, 0.0), pt(0.5, 0.5), pt(0.5, 0.5), pt(1.0, 1.0)]));
        assert!(!is_identity_curve(&[pt(0.0, 0.0), pt(f32::NAN, f32::NAN), pt(1.0, 1.0)]));
    }

    #[test]
    fn is_endpoint_line_keeps_intermediate_anchors() {
        let pt = |x: f32, y: f32| CurvePoint { input: x, output: y };
        assert!(is_endpoint_line(&[]));
        assert!(is_endpoint_line(&[pt(0.5, 0.5)]));
        assert!(is_endpoint_line(&[pt(0.0, 0.0), pt(1.0, 1.0)]));
        assert!(!is_endpoint_line(&[pt(0.0, 0.0), pt(0.5, 0.5), pt(1.0, 1.0)]));
        assert!(!is_endpoint_line(&[pt(0.0, 0.1), pt(1.0, 1.0)]));
    }
}
