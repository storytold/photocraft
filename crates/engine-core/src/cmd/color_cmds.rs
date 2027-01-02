//! Colour management commands and helpers: document profiles (Edit › Assign / Convert to
//! Profile), CMS-based Image › Mode conversions, soft proofing (View › Proof Setup / Proof
//! Colors / Gamut Warning) and the display transform the canvas applies.
//!
//! Document space: `Document::icc_profile` holds the document's ICC bytes (kept byte-exact
//! from PSD resource 1039 / PNG iCCP / JPEG APP2 / TIFF). `None` means untagged: RGB and gray
//! documents are then taken in the working space of Color Settings ([`ColorState::working`],
//! sRGB and the default working gray unless the settings say otherwise, #14224), the other modes
//! in the mode's built-in default (the built-in coated CMYK, Lab D50).
//!
//! Compositing stays in document space for RGB and gray documents. CMYK and Lab documents are
//! composited in sRGB after a per-layer conversion with the built-in profiles (see
//! `photocraft_color::convert`), so their [`composite_profile`] is sRGB; documents tagged with
//! a different CMYK profile therefore display approximately until compositing is mode-native.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use craft_cms::convert::CmykConverter;

use craft_cms::{Builtin, ColorSpace, GamutCheck, Intent, Lut3d, Profile, SampleKind, Transform};
use photocraft_color::convert::{CmykSpace, with_cmyk_space};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{DocId, Document, Effect, Fill, FxPaint, Layer, LayerContent, PreparedDuotone, TextStyles};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub use extract_channel::grayscale_keeps_one_channel;

#[cfg(test)]
mod convert_profile_fogra39_tests;
#[cfg(test)]
mod convert_profile_same_tests;
#[cfg(test)]
#[path = "duotone_to_grayscale_tests.rs"]
mod duotone_to_grayscale_tests;
mod extract_channel;
pub mod gradient_projection;
#[cfg(test)]
mod gray32_to_rgb_fill_tests;
mod profile_dither;
#[cfg(test)]
mod proof_default_working_cmyk_tests;
#[cfg(test)]
mod working_profile_file_tests;

// ------------------------------------------------------------------ state

/// View › Proof Setup settings.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct ProofSetup {
    /// What the user asked for (built-in id or path), for display.
    pub name: String,
    #[plain_data(assume = "craft-cms profile: parsed tables and bytes, no interior mutability")]
    pub profile: Arc<Profile>,
    #[plain_data(assume = "craft-cms rendering intent: a fieldless enum")]
    pub intent: Intent,
    pub bpc: bool,
    /// Simulate paper colour (absolute colorimetric proof → display, black ink simulated).
    pub simulate_paper: bool,
    /// What is simulated: the profile itself, one or more of its plates, an RGB display or a
    /// colour vision deficiency (see `proof_sim`).
    pub kind: crate::proof_sim::ProofKind,
    /// Fixed RGB preset chosen from the `View › Proof Setup` menu (`internetStandardRgb` or
    /// `monitorRgb`); `None` for Working CMYK, Custom…, and simulation kinds.
    pub preset: Option<crate::proof_sim::ProofPreset>,
}

impl ProofSetup {
    /// Menu item id for the default proof setup (Working CMYK).
    pub const DEFAULT_MENU_ITEM: &'static str = "view.proofSetup.workingCmyk";

    /// The `View › Proof Setup` menu item id that matches this setup.
    pub fn menu_item(&self) -> &'static str {
        use crate::proof_sim::{ProofKind, ProofPreset};
        match self.kind {
            ProofKind::Plate(0) => "view.proofSetup.workingCyanPlate",
            ProofKind::Plate(1) => "view.proofSetup.workingMagentaPlate",
            ProofKind::Plate(2) => "view.proofSetup.workingYellowPlate",
            ProofKind::Plate(_) => "view.proofSetup.workingBlackPlate",
            ProofKind::CmyPlate => "view.proofSetup.workingCmyPlate",
            ProofKind::LegacyMacintoshRgb => "view.proofSetup.legacyMacintoshRgb",
            ProofKind::Protanopia => "view.proofSetup.colorBlindnessProtanopia",
            ProofKind::Deuteranopia => "view.proofSetup.colorBlindnessDeuteranopia",
            ProofKind::Profile => {
                if self.intent != Intent::RelativeColorimetric || !self.bpc || self.simulate_paper {
                    return "view.proofSetup.custom";
                }
                match self.preset {
                    Some(ProofPreset::InternetStandardRgb) if self.name == "srgb" => "view.proofSetup.internetStandardRgb",
                    Some(ProofPreset::MonitorRgb) if self.name == "srgb" => "view.proofSetup.monitorRgb",
                    // `proof_setup` resolves `working` and `default` in CMYK mode, so they name the working CMYK too.
                    None if matches!(self.name.as_str(), "working-cmyk" | "workingCmyk" | "working" | "default") => Self::DEFAULT_MENU_ITEM,
                    _ => "view.proofSetup.custom",
                }
            }
        }
    }
}

impl Default for ProofSetup {
    fn default() -> Self {
        // One shared copy of the built-in profile: every proof-state read of a document without its own setup makes a
        // default, and copying the profile each time costs about half a millisecond.
        static COATED_CMYK: std::sync::OnceLock<Arc<Profile>> = std::sync::OnceLock::new();
        ProofSetup {
            name: "working-cmyk".into(),
            profile: Arc::clone(COATED_CMYK.get_or_init(|| Arc::new(Builtin::CoatedCmyk.profile().clone()))),
            intent: Intent::RelativeColorimetric,
            bpc: true,
            simulate_paper: false,
            kind: crate::proof_sim::ProofKind::Profile,
            preset: None,
        }
    }
}

/// Per-document proofing state the UI reads (see [`ColorState::proof`]).
#[derive(Clone, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct ProofView {
    pub setup: ProofSetup,
    /// View › Proof Colors.
    pub enabled: bool,
    /// View › Gamut Warning.
    pub gamut_warning: bool,
    pub gamut_threshold: f32,
}

type DisplayKey = (u64, u64, Option<(u64, Intent, bool, bool)>);

/// Colour management policy for documents whose embedded profile differs from the working
/// space (Edit › Color Settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    /// Keep the embedded profile.
    #[default]
    Preserve,
    /// Convert the pixels to the working space.
    Convert,
    /// Discard the embedded profile (the document is assumed to be in the working space).
    Off,
}

impl Policy {
    pub fn id(self) -> &'static str {
        match self {
            Policy::Preserve => "preserve",
            Policy::Convert => "convert",
            Policy::Off => "off",
        }
    }
    pub fn parse(s: &str) -> Option<Policy> {
        match s {
            "preserve" | "preserveEmbedded" => Some(Policy::Preserve),
            "convert" | "convertToWorking" => Some(Policy::Convert),
            "off" => Some(Policy::Off),
            _ => None,
        }
    }
}

/// Edit › Color Settings: working spaces, colour management policies and conversion options.
/// Honoured when files are opened ([`ColorExt::open_document`](crate::color_cmds::ColorExt::open_document)), by Image › Mode conversions
/// and by "working" profile specs (Convert to Profile, Proof Setup). An untagged RGB or Grayscale
/// document is taken in the working space as well, on screen and in conversions (#14224).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", remote = "Self")]
pub struct ColorSettings {
    /// Working spaces: built-in profile ids (see `edit.profileInfo`) or `.icc` paths.
    pub working_rgb: String,
    pub working_cmyk: String,
    pub working_gray: String,
    pub policy_rgb: Policy,
    pub policy_cmyk: Policy,
    pub policy_gray: Policy,
    /// Ask what to do when an opened file's embedded profile differs from the working space.
    pub ask_on_mismatch: bool,
    pub ask_on_paste: bool,
    /// Ask when an opened file has no profile.
    pub ask_on_missing: bool,
    /// Conversion options: rendering intent and black point compensation.
    pub intent: String,
    pub bpc: bool,
    pub dither: bool,
    /// Advanced › "Blend Text Colors Using Gamma": the field's value, 1.00 to 3.00 (Photoshop's
    /// default 1.45). While [`blend_text_gamma_on`](Self::blend_text_gamma_on) is set, type layers
    /// mix anti-aliased edges in this gamma ([`text_gamma`](Self::text_gamma),
    /// `photocraft_compose::psblend::set_text_gamma`); the field keeps it while the box is off.
    pub blend_text_gamma: f32,
    /// Advanced › the "Blend Text Colors Using Gamma" checkbox (on by default).
    pub blend_text_gamma_on: bool,
    /// Working Spaces › Spot: the dot gain, in percent at a 50 % dot, that previews of spot
    /// channels add (Photoshop's default Dot Gain 20 %; its menu offers 10–30 % and custom
    /// values). Lives in the compositor too (`photocraft_compose::multichannel::set_spot_dot_gain`).
    pub spot_dot_gain: f32,
    /// Advanced › "Desaturate Monitor Colors By": the field's value, a whole percent 0 to 100
    /// (default 20). While [`desaturate_monitor_colors_on`](Self::desaturate_monitor_colors_on)
    /// is set, the canvas display is desaturated by it ([`monitor_desaturation`](Self::monitor_desaturation),
    /// `display_color`); document pixels and exports are not. The field keeps it while the box is off.
    pub desaturate_monitor_colors: u32,
    /// Advanced › the "Desaturate Monitor Colors By" checkbox (off by default).
    pub desaturate_monitor_colors_on: bool,
    /// Monitor profile the canvas is displayed in: `auto` (the main display's profile when the
    /// platform supplies it, else sRGB), a built-in RGB profile id or an `.icc` path.
    pub monitor_profile: String,
    /// The Settings menu: the named setup these values come from (one of
    /// [`COLOR_SETTINGS_PRESETS`]), or [`CUSTOM_SETTINGS`] once anything differs (#14229).
    pub preset: String,
}

impl Default for ColorSettings {
    fn default() -> Self {
        Self {
            working_rgb: Builtin::Srgb.id().into(),
            working_cmyk: Builtin::CoatedCmyk.id().into(),
            // Photoshop's default working gray is Dot Gain 20 %.
            working_gray: Builtin::DotGain20Compat.id().into(),
            policy_rgb: Policy::Preserve,
            policy_cmyk: Policy::Preserve,
            policy_gray: Policy::Preserve,
            ask_on_mismatch: true,
            ask_on_paste: true,
            ask_on_missing: false,
            intent: Intent::RelativeColorimetric.id().into(),
            bpc: true,
            dither: true,
            blend_text_gamma: photocraft_compose::psblend::TEXT_GAMMA,
            blend_text_gamma_on: true,
            spot_dot_gain: photocraft_compose::multichannel::SPOT_DOT_GAIN,
            desaturate_monitor_colors: DEFAULT_MONITOR_DESATURATION,
            desaturate_monitor_colors_on: false,
            monitor_profile: "auto".into(),
            // PhotoCraft's defaults match none of the named setups.
            preset: CUSTOM_SETTINGS.into(),
        }
    }
}

/// Desaturate Monitor Colors By's default and largest value, in percent.
pub const DEFAULT_MONITOR_DESATURATION: u32 = 20;
pub const MAX_MONITOR_DESATURATION: u32 = 100;

/// The Settings menu's entry for values that match no named setup.
pub const CUSTOM_SETTINGS: &str = "Custom";

/// The named setups of Color Settings' Settings menu, in menu order (#14229).
pub const COLOR_SETTINGS_PRESETS: [&str; 13] = [
    "Europe General Purpose 3",
    "Europe Prepress 3",
    "Europe Web/Internet 2",
    "Monitor Color",
    "Japan Color for Newspaper",
    "Japan General Purpose 2",
    "Japan Magazine Advertisement Color",
    "Japan Prepress 2",
    "Japan Web/Internet",
    "North America General Purpose 2",
    "North America Newspaper",
    "North America Prepress 2",
    "North America Web/Internet",
];

/// The named setup whose working RGB follows the monitor profile.
const MONITOR_COLOR: &str = "Monitor Color";

/// The RGB entry of "Monitor Color": the monitor profile (see [`ColorState::monitor_rgb_for`]).
const MONITOR_RGB: &str = "monitor";

/// What one named setup sets. Spaces PhotoCraft doesn't ship stand in for the closest built-in:
/// the wide-gamut RGB is `adobe-rgb-compat`; Coated FOGRA39 is `coated-fogra39`, every other
/// press (SWOP, Japan Color, Japan Web Coated (Ad), US Newsprint) the generic `coated-cmyk`
/// (#3499); Dot Gain 15 % and 25 % gray the Dot Gain 20 %-compatible gray. Spot dot gains are exact.
struct SettingsPreset {
    name: &'static str,
    rgb: &'static str,
    cmyk: &'static str,
    gray: &'static str,
    spot: f32,
    /// RGB, CMYK, Gray.
    policies: [Policy; 3],
    /// Ask When Opening (mismatch), Ask When Pasting, Missing Profiles: Ask When Opening.
    ask: [bool; 3],
    intent: Intent,
}

/// A row of [`SETTINGS_PRESETS`], in the table's column order.
#[allow(clippy::too_many_arguments)]
const fn preset(
    name: &'static str,
    rgb: &'static str,
    cmyk: &'static str,
    gray: &'static str,
    spot: f32,
    policies: [Policy; 3],
    ask: [bool; 3],
    intent: Intent,
) -> SettingsPreset {
    SettingsPreset { name, rgb, cmyk, gray, spot, policies, ask, intent }
}

const SETTINGS_PRESETS: [SettingsPreset; 13] = {
    use Intent::{Perceptual as PER, RelativeColorimetric as REL};
    use Policy::{Convert as C, Off, Preserve as P};
    const SRGB: &str = "srgb";
    const WIDE: &str = "adobe-rgb-compat";
    const FOGRA39: &str = "coated-fogra39";
    const COATED: &str = "coated-cmyk";
    const DOT_GAIN: &str = "dot-gain-20-compat";
    const GAMMA_22: &str = "gray-gamma-2.2";
    [
        preset("Europe General Purpose 3", SRGB, FOGRA39, DOT_GAIN, 15.0, [P, P, P], [false, false, false], REL),
        preset("Europe Prepress 3", WIDE, FOGRA39, DOT_GAIN, 15.0, [P, P, P], [true, true, true], REL),
        preset("Europe Web/Internet 2", SRGB, FOGRA39, GAMMA_22, 15.0, [C, P, P], [true, true, false], REL),
        preset("Monitor Color", MONITOR_RGB, COATED, GAMMA_22, 20.0, [Off, Off, Off], [true, false, false], REL),
        preset("Japan Color for Newspaper", WIDE, COATED, DOT_GAIN, 25.0, [P, P, P], [true, true, true], PER),
        preset("Japan General Purpose 2", SRGB, COATED, DOT_GAIN, 15.0, [P, P, P], [false, false, false], PER),
        preset("Japan Magazine Advertisement Color", WIDE, COATED, DOT_GAIN, 15.0, [P, P, P], [true, true, true], PER),
        preset("Japan Prepress 2", WIDE, COATED, DOT_GAIN, 15.0, [P, P, P], [true, true, true], PER),
        preset("Japan Web/Internet", SRGB, COATED, GAMMA_22, 15.0, [C, P, P], [true, true, false], PER),
        preset("North America General Purpose 2", SRGB, COATED, DOT_GAIN, 20.0, [P, P, P], [false, false, false], REL),
        preset("North America Newspaper", WIDE, COATED, DOT_GAIN, 25.0, [P, P, P], [true, true, true], PER),
        preset("North America Prepress 2", WIDE, COATED, DOT_GAIN, 20.0, [P, P, P], [true, true, true], REL),
        preset("North America Web/Internet", SRGB, COATED, GAMMA_22, 20.0, [C, P, P], [true, true, false], REL),
    ]
};

/// `from` with the named setup `name` applied (#14229): its working spaces, policies, Ask
/// boxes, intent, and Black Point Compensation and Dither on; Blend Text Colors Using Gamma on
/// at 1.45, as a scripted preset sets it. "Monitor Color" takes `monitor_rgb` as its working RGB.
/// `None` for a name that isn't one of [`COLOR_SETTINGS_PRESETS`].
pub fn preset_setup(from: &ColorSettings, name: &str, monitor_rgb: &str) -> Option<ColorSettings> {
    let p = SETTINGS_PRESETS.iter().find(|p| p.name == name)?;
    let rgb = if p.rgb == MONITOR_RGB { monitor_rgb } else { p.rgb };
    let [policy_rgb, policy_cmyk, policy_gray] = p.policies;
    let [ask_on_mismatch, ask_on_paste, ask_on_missing] = p.ask;
    Some(ColorSettings {
        working_rgb: rgb.into(),
        working_cmyk: p.cmyk.into(),
        working_gray: p.gray.into(),
        policy_rgb,
        policy_cmyk,
        policy_gray,
        ask_on_mismatch,
        ask_on_paste,
        ask_on_missing,
        intent: p.intent.id().into(),
        bpc: true,
        dither: true,
        blend_text_gamma: photocraft_compose::psblend::TEXT_GAMMA,
        blend_text_gamma_on: true,
        spot_dot_gain: p.spot,
        // A setup turns Desaturate Monitor Colors off at 20 % (#14244).
        desaturate_monitor_colors: DEFAULT_MONITOR_DESATURATION,
        desaturate_monitor_colors_on: false,
        preset: p.name.into(),
        // The rest (the monitor profile) is not part of a setup. A setting a setup does
        // set belongs above, and in `same_setup`.
        ..from.clone()
    })
}

/// Is `name` an entry of the Settings menu (a named setup or Custom)?
pub fn is_settings_preset(name: &str) -> bool {
    name == CUSTOM_SETTINGS || COLOR_SETTINGS_PRESETS.contains(&name)
}

/// Do `a` and `b` agree on everything a named setup sets? (Blend Text Colors Using Gamma and the
/// monitor profile are not part of it.)
fn same_setup(a: &ColorSettings, b: &ColorSettings) -> bool {
    (&a.working_rgb, &a.working_cmyk, &a.working_gray, a.spot_dot_gain.to_bits())
        == (&b.working_rgb, &b.working_cmyk, &b.working_gray, b.spot_dot_gain.to_bits())
        && (a.policy_rgb, a.policy_cmyk, a.policy_gray) == (b.policy_rgb, b.policy_cmyk, b.policy_gray)
        && (a.ask_on_mismatch, a.ask_on_paste, a.ask_on_missing) == (b.ask_on_mismatch, b.ask_on_paste, b.ask_on_missing)
        && (&a.intent, a.bpc, a.dither) == (&b.intent, b.bpc, b.dither)
        && (a.desaturate_monitor_colors, a.desaturate_monitor_colors_on) == (b.desaturate_monitor_colors, b.desaturate_monitor_colors_on)
}

/// The lowest text blending gamma the field takes; 1 also mixes the encoded values, as the box off does.
pub const MIN_TEXT_GAMMA: f32 = 1.0;

impl serde::Serialize for ColorSettings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        ColorSettings::serialize(self, serializer)
    }
}

impl<'de> serde::Deserialize<'de> for ColorSettings {
    /// Reads the settings, and settings saved before the checkbox (#14243): those held one number,
    /// `blendTextGamma`, with 1 meaning off. A 1 there loads as the box off with 1.45 in the
    /// field, any other number as the box on with that number (one out of range is then reported
    /// by the saved-preferences check, as in the new format).
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        let legacy = raw.as_object().is_some_and(|m| m.contains_key("blendTextGamma") && !m.contains_key("blendTextGammaOn"));
        let mut settings = ColorSettings::deserialize(raw).map_err(serde::de::Error::custom)?;
        if legacy && settings.blend_text_gamma == MIN_TEXT_GAMMA {
            settings.blend_text_gamma = photocraft_compose::psblend::TEXT_GAMMA;
            settings.blend_text_gamma_on = false;
        }
        Ok(settings)
    }
}

impl ColorSettings {
    /// The gamma type layers blend their colours in: the field's value while the box is on, else 1
    /// (a mix of the encoded values).
    pub fn text_gamma(&self) -> f32 {
        if self.blend_text_gamma_on { self.blend_text_gamma } else { 1.0 }
    }

    /// How much the canvas display is desaturated, 0 (not at all) to 1 (gray): Desaturate Monitor
    /// Colors By's percent while its box is on, else 0.
    pub fn monitor_desaturation(&self) -> f32 {
        if self.desaturate_monitor_colors_on { self.desaturate_monitor_colors.min(MAX_MONITOR_DESATURATION) as f32 / 100.0 } else { 0.0 }
    }

    pub fn intent(&self) -> Intent {
        Intent::parse(&self.intent).unwrap_or(Intent::RelativeColorimetric)
    }
    /// Policy for documents in `mode`'s colour space (Lab documents are never converted).
    pub fn policy(&self, mode: ColorMode) -> Policy {
        match mode_space(mode) {
            ColorSpace::Cmyk => self.policy_cmyk,
            ColorSpace::Gray => self.policy_gray,
            ColorSpace::Rgb => self.policy_rgb,
            _ => Policy::Preserve,
        }
    }
    fn working_spec(&self, space: ColorSpace) -> Option<&str> {
        Some(match space {
            ColorSpace::Rgb => &self.working_rgb,
            ColorSpace::Cmyk => &self.working_cmyk,
            ColorSpace::Gray => &self.working_gray,
            _ => return None,
        })
    }
}

/// Check that each working space resolves to the right colour space and RGB can be both a
/// source and editing destination for the configured rendering intent.
pub fn validate_settings(c: &ColorSettings) -> std::result::Result<(), String> {
    let g = c.blend_text_gamma;
    if !(g.is_finite() && (MIN_TEXT_GAMMA..=photocraft_compose::psblend::MAX_TEXT_GAMMA).contains(&g)) {
        return Err(format!("`blendTextGamma` {g} is not in {MIN_TEXT_GAMMA:.2}..{:.2}", photocraft_compose::psblend::MAX_TEXT_GAMMA));
    }
    for (space, spec) in [(ColorSpace::Rgb, &c.working_rgb), (ColorSpace::Cmyk, &c.working_cmyk), (ColorSpace::Gray, &c.working_gray)] {
        let p = resolve_profile(spec, None, space_mode(space)).map_err(|e| e.to_string())?;
        if p.color_space != space {
            return Err(format!("working space `{spec}` is {:?}, not {space:?}", p.color_space));
        }
        if space == ColorSpace::Rgb {
            p.pcs_to_device(c.intent()).map_err(|e| format!("working RGB space `{spec}` cannot be a destination for {}: {e}", c.intent().id()))?;
            p.device_to_pcs(c.intent()).map_err(|e| format!("working RGB space `{spec}` cannot be a source for {}: {e}", c.intent().id()))?;
        }
    }
    let m = c.monitor_profile.as_str();
    if !(m.is_empty() || m == "auto") {
        let p = resolve_profile(m, None, Some(ColorMode::Rgb)).map_err(|e| e.to_string())?;
        if p.color_space != ColorSpace::Rgb {
            return Err(format!("monitor profile `{m}` is {:?}, not RGB", p.color_space));
        }
    }
    if Intent::parse(&c.intent).is_none() {
        return Err(format!("unknown intent `{}` (perceptual|relative|saturation|absolute)", c.intent));
    }
    if c.desaturate_monitor_colors > MAX_MONITOR_DESATURATION {
        return Err(format!("`desaturateMonitorColors` {} is not in 0..{MAX_MONITOR_DESATURATION} %", c.desaturate_monitor_colors));
    }
    if !(c.spot_dot_gain.is_finite() && (0.0..=photocraft_compose::multichannel::MAX_SPOT_DOT_GAIN).contains(&c.spot_dot_gain)) {
        return Err(format!("spot dot gain must be 0..{} %", photocraft_compose::multichannel::MAX_SPOT_DOT_GAIN));
    }
    if !is_settings_preset(&c.preset) {
        return Err(format!("unknown preset `{}` ({CUSTOM_SETTINGS}, {})", c.preset, COLOR_SETTINGS_PRESETS.join(", ")));
    }
    Ok(())
}

/// Session-wide colour settings and caches ([`ColorExt::color`]).
#[derive(Default)]
pub struct ColorState {
    /// Edit › Color Settings (persisted with the preferences).
    pub settings: ColorSettings,
    proofs: craft_tracked::Tracked<HashMap<DocId, ProofView>>,
    /// The displays and their ICC profiles as read by the platform, primary (menu-bar) display
    /// first (used when Color Settings › Monitor Profile is `auto`; none = sRGB display).
    pub displays: Vec<crate::display_color::Display>,
    /// Whether `displays` was read, or why not (see [`ColorState::set_displays`]).
    pub monitor_detection: crate::display_color::MonitorDetection,
    /// The display showing the main window (set by the UI each frame; `None` = unknown, the
    /// primary display). Other windows pass their own display to the `*_for` methods.
    pub main_display: Option<u32>,
    display_cache: Mutex<HashMap<DisplayKey, Arc<Transform>>>,
    working_cmyk: Mutex<Option<WorkingCmyk>>,
    custom_rgb_profile: Mutex<Option<(String, Arc<Profile>)>>,
    /// What keeps a silent file of the RGB, CMYK and Gray working space being asked again while the setting names it.
    /// Each with the path it was taken for.
    held: [Mutex<Option<(String, crate::silent_path::Hold)>>; 3],
    pub(crate) display: crate::display_color::DisplayCaches,
    /// View › 32-bit Preview Options per document.
    pub hdr: HashMap<DocId, crate::proof_sim::HdrPreview>,
}

/// When a profile file was last written and how long it is: enough to tell that the file behind a working-space
/// setting was replaced, without reading it every frame.
type FileStamp = (std::time::SystemTime, u64);

struct WorkingCmyk {
    spec: Option<String>,
    stamp: Option<FileStamp>,
    converter: CmykConverter,
}

impl ColorState {
    /// The working CMYK converter, refreshed when the selected profile or its file changes. A profile that can't be used
    /// (a file holding no CMYK profile) is remembered with the built-in one in its place, as callers ask per frame. A file
    /// that doesn't answer or can't be read is not: the built-in one stands in and the next call tries again.
    pub fn working_cmyk_converter(&self) -> CmykConverter {
        let spec = self.working_space_spec(ColorMode::Cmyk);
        let file = spec.filter(|spec| spec_is_path(spec));
        // Asked once: a file on a server that is off is not opened, which would wait as long as the system does.
        if spec.is_some_and(|spec| !self.working_file_answers(ColorSpace::Cmyk, spec)) {
            return CmykConverter::coated().clone();
        }
        let stamp = file.and_then(stamp_of);
        let mut cached = self.working_cmyk.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cached.as_ref().filter(|entry| entry.spec.as_deref() == spec && entry.stamp == stamp) {
            return entry.converter.clone();
        }
        *cached = None;
        let mode = ColorMode::Cmyk;
        let profile = match (file, spec) {
            (Some(path), _) => {
                // One guarded read tells a file that can't be read right now, which may be the next time with the same
                // stamp, from one whose contents are no profile.
                let Ok(bytes) = crate::file_cmds::read_file(path) else { return CmykConverter::coated().clone() };
                Profile::parse(&bytes).ok().map(Arc::new)
            }
            (None, Some(spec)) => resolve_profile(spec, None, Some(mode)).ok(),
            (None, None) => Some(working_profile(mode)),
        };
        let usable = profile.filter(|p| p.color_space == ColorSpace::Cmyk).and_then(|p| CmykConverter::new(p).ok());
        let converter = usable.unwrap_or_else(|| CmykConverter::coated().clone());
        *cached = Some(WorkingCmyk { spec: spec.map(str::to_owned), stamp, converter: converter.clone() });
        converter
    }

    /// The profile of the working CMYK converter last made for the current setting, from memory: nothing is read.
    pub(crate) fn read_working_cmyk(&self) -> Option<Arc<Profile>> {
        let cached = self.working_cmyk.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cached.as_ref().filter(|entry| entry.spec.as_deref() == self.working_space_spec(ColorMode::Cmyk));
        entry.map(|entry| Arc::clone(entry.converter.profile()))
    }

    /// Changes whenever [`Self::working`] may give another profile for the same setting because the file's server
    /// stopped or started answering. Asks nothing; a caller that caches what `working` gave reads this before calling
    /// `working` and takes it into its key.
    pub fn working_space_revision(&self) -> u64 {
        crate::silent_path::revision()
    }

    /// The last write time and length of the ICC file the working space of `mode` names; `None` for a built-in and for
    /// a file that is missing or doesn't answer. Reads no profile: a caller that caches what [`Self::working`] gave
    /// takes this and [`Self::working_space_revision`] into its key, both read before calling `working`.
    pub fn working_space_stamp(&self, mode: ColorMode) -> Option<(std::time::SystemTime, u64)> {
        self.file_stamp(mode_space(mode), self.working_space_spec(mode)?)
    }

    /// The working profile of a mode from Color Settings (the built-in default when the
    /// setting does not resolve or cannot be both an RGB source and editing destination).
    pub fn working(&self, mode: ColorMode) -> Arc<Profile> {
        self.working_space_spec(mode).and_then(|spec| self.configured_working_profile(mode, spec)).unwrap_or_else(|| working_profile(mode))
    }

    /// Whether the working space `spec` of `space` can be read without a long wait (a built-in always can).
    fn working_file_answers(&self, space: ColorSpace, spec: &str) -> bool {
        let (answered, hold) = if spec_is_path(spec) { crate::silent_path::answers(spec) } else { (true, None) };
        let held = match space {
            ColorSpace::Rgb => self.held.first(),
            ColorSpace::Cmyk => self.held.get(1),
            ColorSpace::Gray => self.held.get(2),
            _ => None,
        };
        if let Some(held) = held {
            // The retries follow the setting: a path this working space named before is let go.
            *held.lock().unwrap_or_else(|e| e.into_inner()) = hold.map(|hold| (spec.to_owned(), hold));
        }
        answered
    }

    /// Lets go of the silent files no working space names any more. Call it after `settings` was replaced (preference
    /// reset, update or load, Color Settings): the retries of a path stop without anything being asked.
    pub(crate) fn release_unnamed_holds(&self) {
        for (held, space) in self.held.iter().zip([ColorSpace::Rgb, ColorSpace::Cmyk, ColorSpace::Gray]) {
            let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
            if held.as_ref().is_some_and(|(path, _)| self.settings.working_spec(space) != Some(path.as_str())) {
                *held = None;
            }
        }
    }

    /// The [`FileStamp`] of the working space `spec` of `space` when it names an ICC file (as `resolve_profile` reads it)
    /// that exists and answers.
    fn file_stamp(&self, space: ColorSpace, spec: &str) -> Option<FileStamp> {
        if !self.working_file_answers(space, spec) || !spec_is_path(spec) {
            return None;
        }
        stamp_of(spec)
    }

    /// Waits for the working space file `spec` names (as [`Self::working_reads_file`] takes it), as long as the system
    /// does. A command that writes pixels or a profile tag from a working space calls this first, so the built-in
    /// profile that stands in for a slow file never ends up in its result.
    pub(crate) fn await_working(&self, spec: Option<&str>, mode: ColorMode) {
        if let Some(path) = working_space_named(spec, mode).and_then(|space| self.settings.working_spec(space)).filter(|path| spec_is_path(path)) {
            crate::silent_path::wait_for(path);
        }
    }

    /// [`Self::await_working`] for the profile [`Self::document_profile`] takes `doc` in.
    pub(crate) fn await_untagged(&self, doc: &Document) {
        if matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && embedded_profile(doc).is_none() {
            self.await_working(None, doc.mode);
        }
    }

    fn cached_custom_rgb_profile(&self, spec: &str) -> Option<Arc<Profile>> {
        let mut cached = self.custom_rgb_profile.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_spec, profile)) = cached.as_ref()
            && cached_spec == spec
        {
            return Some(Arc::clone(profile));
        }
        let custom = CustomRgb::from_spec(spec).ok()?;
        let profile = Arc::new(custom.build_profile().ok()?);
        *cached = Some((spec.to_owned(), Arc::clone(&profile)));
        Some(profile)
    }

    fn configured_working_profile(&self, mode: ColorMode, spec: &str) -> Option<Arc<Profile>> {
        let space = mode_space(mode);
        // A file on a server that is off counts as missing until it answers.
        if !self.working_file_answers(space, spec) {
            return None;
        }
        if space == ColorSpace::Rgb && is_custom_rgb_spec(spec) {
            let profile = self.cached_custom_rgb_profile(spec)?;
            return self.works_as_working(&profile, space).then_some(profile);
        }
        resolve_profile(spec, None, Some(mode)).ok().filter(|p| self.works_as_working(p, space))
    }

    /// Whether resolving `spec` (as [`Self::resolve`] does with `mode`; `None` is the mode's
    /// working space, as for an Image › Mode conversion without a `profile`) would read a
    /// working space from Color Settings that is not a built-in profile, i.e. a file. Automation
    /// sessions refuse that: it is a path the caller's directory capabilities do not cover.
    pub fn working_reads_file(&self, spec: Option<&str>, mode: ColorMode) -> bool {
        let Some(space) = working_space_named(spec, mode) else { return false };
        // As `resolve_profile` reads it: a stale id that is neither built in nor a path reads
        // nothing (`working` falls back to the built-in default).
        self.settings.working_spec(space).is_some_and(spec_is_path)
    }

    /// The working RGB "Monitor Color" sets, with Monitor Profile at `monitor_profile`: that
    /// profile when it names one; for `auto`, the built-in matching the main display's profile,
    /// sRGB when none does (a display profile is only bytes here, so it can't be a working
    /// space spec).
    pub fn monitor_rgb_for(&self, monitor_profile: &str) -> String {
        if !(monitor_profile.is_empty() || monitor_profile == "auto") {
            return monitor_profile.to_string();
        }
        let display = self.main_display.and_then(|id| self.displays.iter().find(|d| d.id == id)).or(self.displays.first());
        let description = display.and_then(|d| d.icc.as_deref()).and_then(|b| Profile::parse(b).ok()).map(|p| p.description);
        description
            .and_then(|n| Builtin::from_profile_name(&n))
            .filter(|b| b.profile().color_space == ColorSpace::Rgb)
            .unwrap_or(Builtin::Srgb)
            .id()
            .to_string()
    }

    /// `from` with the named setup `name` applied (see [`preset_setup`]), its Monitor RGB that
    /// of `from`'s Monitor Profile ([`ColorState::monitor_rgb_for`]).
    pub fn preset_settings(&self, from: &ColorSettings, name: &str) -> Option<ColorSettings> {
        preset_setup(from, name, &self.monitor_rgb_for(&from.monitor_profile))
    }

    /// Resolve a profile spec, reading "working…" specs from Color Settings.
    pub fn resolve(&self, spec: &str, doc: Option<&Document>, mode: Option<ColorMode>) -> Result<Arc<Profile>> {
        match spec {
            "working" | "default" => Ok(self.working(mode.or(doc.map(|d| d.mode)).unwrap_or(ColorMode::Rgb))),
            "working-cmyk" | "workingCmyk" => Ok(self.working(ColorMode::Cmyk)),
            "working-rgb" | "workingRgb" => Ok(self.working(ColorMode::Rgb)),
            "working-gray" | "workingGray" => Ok(self.working(ColorMode::Grayscale)),
            _ => resolve_profile(spec, doc, mode),
        }
    }

    /// The profile an untagged document is taken in: Color Settings' working space for the two
    /// modes #14224 measures, otherwise the mode's built-in default, as [`working_profile`] gives.
    pub fn untagged_profile(&self, doc: &Document) -> Arc<Profile> {
        match doc.mode {
            ColorMode::Rgb | ColorMode::Grayscale => self.working(doc.mode),
            _ => working_profile(doc.mode),
        }
    }

    /// The document's profile as this session sees it: [`document_profile`], except that an
    /// untagged RGB or Grayscale document falls back to Color Settings' working space instead of
    /// the mode's built-in default (#14224). A tagged document, and every other mode, resolve
    /// exactly as the free function does.
    pub fn document_profile(&self, doc: &Document) -> Arc<Profile> {
        embedded_profile(doc).unwrap_or_else(|| self.untagged_profile(doc))
    }

    /// [`composite_profile`] as this session sees it: an untagged document's composite is
    /// described by the working space it is shown in (#14224).
    pub fn composite_profile(&self, doc: &Document) -> Arc<Profile> {
        match mode_space(doc.mode) {
            ColorSpace::Rgb => self.document_profile(doc),
            ColorSpace::Gray => {
                let p = self.document_profile(doc);
                // sGray is a TRC profile, so its RGB view always exists; sRGB is the last resort.
                p.gray_as_rgb().or_else(|| Builtin::SGray.profile().gray_as_rgb()).map(Arc::new).unwrap_or_else(|| Arc::new(Builtin::Srgb.profile().clone()))
            }
            _ => Arc::new(Builtin::Srgb.profile().clone()),
        }
    }

    /// Whether this session takes `doc` in a working space that is a profile file: the document
    /// has no usable embedded profile, so [`Self::untagged_profile`] falls back to Color Settings'
    /// working space of its mode, and that setting is not built in (see
    /// [`Self::working_reads_file`]). Automation sessions refuse to read it.
    pub fn untagged_reads_file(&self, doc: &Document) -> bool {
        matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && embedded_profile(doc).is_none() && self.working_reads_file(None, doc.mode)
    }

    /// The working-space spec Color Settings holds for `mode`, with the intent that spec is
    /// validated against: the cheap stand-in for [`Self::working`] in the display cache key,
    /// which runs on every frame and would otherwise clone the profile's tables (or read its
    /// `.icc` file) each time (#14224).
    pub fn working_space_spec(&self, mode: ColorMode) -> Option<&str> {
        self.settings.working_spec(mode_space(mode))
    }

    /// [`gamut_mask`] as this session sees `doc`: the composite is judged in the profile the canvas
    /// shows it in, so the Gamut Warning count and Color Range › Out of Gamut agree with the pixels
    /// the canvas marks (#14224).
    pub fn gamut_mask(&self, doc: &Document, setup: &ProofSetup, threshold: f32) -> Result<(Vec<u8>, usize)> {
        if proofs_own_inks(doc, &self.document_profile(doc), setup) {
            return Ok(in_gamut(doc));
        }
        gamut_mask_against(doc, &self.composite_profile(doc), setup, threshold)
    }

    /// Apply the colour management policy to a document being opened. Returns what happened
    /// (`action`: kept|converted|discarded|assigned|untagged) and whether to ask the user.
    ///
    /// An RGB file with no embedded profile whose EXIF ColorSpace tag says sRGB (as cameras write)
    /// is opened as sRGB, as in Photoshop; `ignore_exif` (Preferences › File Handling › Ignore
    /// EXIF Profile Tag) treats it as untagged instead. The report then has `exif: true`.
    pub fn open_policy(&self, doc: &mut Document, ignore_exif: bool) -> Value {
        let space = mode_space(doc.mode);
        if !matches!(space, ColorSpace::Rgb | ColorSpace::Cmyk | ColorSpace::Gray) {
            return json!({"action": "kept"});
        }
        let exif_srgb = space == ColorSpace::Rgb
            && !ignore_exif
            && doc.icc_profile.is_none()
            && doc.metadata.exif.as_deref().and_then(|e| photocraft_codecs::exif_color_space(e)) == Some(photocraft_codecs::EXIF_COLOR_SPACE_SRGB);
        if exif_srgb {
            doc.icc_profile = Some(Builtin::Srgb.profile().to_bytes());
        }
        let report = self.apply_open_policy(doc, space, self.working(doc.mode), false);
        if exif_srgb { merge(report, json!({"exif": true})) } else { report }
    }

    /// Whether the profile `tag` of a `mode` document differs in colour from that mode's working space, as the open
    /// policy compares them (by colour, not bytes); for the document tab's mark (#14240). `false` for a tag of another
    /// colour space. The answer is kept per tag and working setting: the tab asks every frame, and the comparison
    /// samples the whole gamut.
    pub fn differs_from_working(&self, mode: ColorMode, tag: &Arc<Vec<u8>>) -> bool {
        type Cache = Mutex<Vec<(Weak<Vec<u8>>, ColorMode, Option<String>, Option<FileStamp>, Intent, bool)>>;
        static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let space = mode_space(mode);
        let spec = self.settings.working_spec(space).map(str::to_owned);
        // A working space named by an ICC file resolves to whatever that file holds now: replacing or restoring the
        // file changes the answer although the setting's text doesn't (CodeRabbit on #16082).
        let stamp = spec.as_deref().and_then(|spec| self.file_stamp(space, spec));
        // `working()` only accepts a profile that converts both ways under the current rendering intent, so the intent
        // is part of the answer too (CodeRabbit on #16082).
        let intent = self.settings.intent();
        {
            let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
            c.retain(|(w, ..)| w.strong_count() > 0);
            if let Some((.., differs)) =
                c.iter().find(|(w, m, s, f, i, _)| w.as_ptr() == Arc::as_ptr(tag) && *m == mode && *s == spec && *f == stamp && *i == intent)
            {
                return *differs;
            }
        }
        let differs = profile_from_bytes(tag).is_ok_and(|p| p.color_space == space && !p.same_colors(&self.working(mode)));
        cache.lock().unwrap_or_else(|e| e.into_inner()).push((Arc::downgrade(tag), mode, spec, stamp, intent, differs));
        differs
    }

    /// The working space of `mode` that a profile file holds, from the bytes `file` a caller with limited file access
    /// read of it; `None` when it can't be one, or no document could be converted to it. The file itself is not read here.
    pub fn working_from_file(&self, mode: ColorMode, file: &[u8]) -> Option<Arc<Profile>> {
        let profile = Profile::parse(file).ok()?;
        let options = craft_cms::TransformOptions { intent: self.settings.intent(), bpc: self.settings.bpc, ..Default::default() };
        // Destination stages alone don't establish that the profile can be linked for this intent.
        (self.works_as_working(&profile, mode_space(mode)) && Transform::exact_with_options(Builtin::Srgb.profile(), &profile, options).is_ok())
            .then(|| Arc::new(profile))
    }

    /// [`ColorState::open_policy`] for an automation open with a usable embedded profile and an already resolved
    /// working space, or the built-in default when `working` is `None`. Reports `conversionSkipped` when conversion
    /// would change the document's mode, and `failed` when a conversion cannot be completed.
    pub fn open_policy_with(&self, doc: &mut Document, working: Option<Arc<Profile>>) -> Value {
        let space = mode_space(doc.mode);
        if !matches!(space, ColorSpace::Rgb | ColorSpace::Cmyk | ColorSpace::Gray) {
            return json!({"action": "kept"});
        }
        self.apply_open_policy(doc, space, working.unwrap_or_else(|| working_profile(doc.mode)), true)
    }

    /// Whether a profile can be the working space of `space`; an RGB one must convert both ways.
    fn works_as_working(&self, p: &Profile, space: ColorSpace) -> bool {
        p.color_space == space
            && (space != ColorSpace::Rgb || (p.pcs_to_device(self.settings.intent()).is_ok() && p.device_to_pcs(self.settings.intent()).is_ok()))
    }

    /// [`ColorState::open_policy`] once the document's profile and the working space are known.
    fn apply_open_policy(&self, doc: &mut Document, space: ColorSpace, working: Arc<Profile>, automation: bool) -> Value {
        let policy = self.settings.policy(doc.mode);
        let embedded = doc.icc_profile.as_ref().and_then(|b| profile_from_bytes(b).ok()).filter(|p| p.color_space == space);
        match embedded {
            Some(emb) => {
                // Compared by colour, not bytes: Photoshop's sRGB IEC61966-2.1 is our working sRGB.
                let mismatch = !emb.same_colors(&working);
                let base = json!({"embedded": emb.description, "working": working.description, "mismatch": mismatch, "policy": policy.id()});
                // 32-bit linear images (EXR/HDR are tagged linear sRGB or linear gray on import)
                // stay linear, as Photoshop keeps 32-bit documents in a linear version of the
                // working space.
                let linear_hdr = opens_linear(doc, &emb) || (doc.depth == SampleType::F32 && is_linear_variant_of(&emb, &working));
                if !mismatch || linear_hdr {
                    return merge(base, json!({"action": "kept"}));
                }
                // An input-only profile can't be the document's space: nothing could be
                // composited into it (#3876). Preserve converts it to the working space instead.
                let input_only = !emb.can_be_destination();
                let report = match policy {
                    Policy::Preserve if !input_only => json!({"action": "kept"}),
                    Policy::Off => {
                        doc.icc_profile = None;
                        json!({"action": "discarded"})
                    }
                    // A mode change can lose document data, such as an Indexed palette or Duotone inks.
                    Policy::Preserve | Policy::Convert if automation && space_mode(working.color_space) != Some(doc.mode) => {
                        json!({"action": "kept", "conversionSkipped": true})
                    }
                    Policy::Preserve | Policy::Convert => match convert_document(doc, &working, self.settings.intent(), self.settings.bpc) {
                        Ok(()) => json!({"action": "converted"}),
                        Err(_) => json!({"action": "kept", "failed": true}),
                    },
                };
                let report = merge(base, merge(report, json!({"ask": self.settings.ask_on_mismatch})));
                if input_only { merge(report, json!({"inputOnly": true})) } else { report }
            }
            None => {
                // Untagged files are assumed to be in the working space; tag them when it is not
                // the built-in default so they display (and save) as intended.
                let default = working_profile(doc.mode);
                let assign = policy != Policy::Off && working.content_hash() != default.content_hash();
                if assign {
                    doc.icc_profile = Some(working.to_bytes());
                }
                json!({"action": if assign { "assigned" } else { "untagged" }, "working": working.description, "policy": policy.id(), "ask": self.settings.ask_on_missing, "missing": true})
            }
        }
    }

    /// Whether opening `doc` asks about its profile first (Ask When Opening, for a mismatched or
    /// missing profile), and if so what the prompt shows: the report [`Self::open_policy`]
    /// would give, with `ask: true` and `action` the answer the policy suggests. Nothing is
    /// changed: the answer is applied with [`Self::resolve_open`] before the document opens.
    pub fn open_question(&self, doc: &Document) -> Option<Value> {
        let space = mode_space(doc.mode);
        if !matches!(space, ColorSpace::Rgb | ColorSpace::Cmyk | ColorSpace::Gray) {
            return None;
        }
        let working = self.working(doc.mode);
        let policy = self.settings.policy(doc.mode);
        let embedded = embedded_profile(doc);
        match embedded {
            Some(emb) => {
                let linear_hdr = opens_linear(doc, &emb) || (doc.depth == SampleType::F32 && is_linear_variant_of(&emb, &working));
                if !self.settings.ask_on_mismatch || emb.same_colors(&working) || linear_hdr {
                    return None;
                }
                let action = match policy {
                    Policy::Preserve => "preserve",
                    Policy::Off => "discard",
                    Policy::Convert => "convert",
                };
                Some(
                    json!({"embedded": emb.description, "working": working.description, "mismatch": true, "policy": policy.id(), "action": action, "ask": true}),
                )
            }
            None if self.settings.ask_on_missing => {
                Some(json!({"working": working.description, "policy": policy.id(), "missing": true, "action": "preserve", "ask": true}))
            }
            None => None,
        }
    }

    /// Applies the answer to an [`Self::open_question`] to a document not opened yet:
    /// `preserve` (keep the embedded profile, or leave an untagged file as is), `convert` to the
    /// working space, `discard` the embedded profile, or `assignWorking` (untagged files).
    pub fn resolve_open(&self, doc: &mut Document, action: &str) -> Result<()> {
        match action {
            "preserve" | "useEmbedded" => Ok(()),
            // An untagged document already lives in the working space, so converting it to that
            // space keeps its samples and only tags it (#14224); a tagged one converts from its
            // embedded profile as before.
            "convert" | "convertToWorking" => {
                let untagged = self.untagged_profile(doc);
                convert_document_from(doc, &untagged, &self.working(doc.mode), self.settings.intent(), self.settings.bpc)
            }
            "discard" | "off" => {
                doc.icc_profile = None;
                Ok(())
            }
            "assignWorking" => {
                doc.icc_profile = Some(self.working(doc.mode).to_bytes());
                Ok(())
            }
            other => Err(EngineError::Other(format!("unknown answer `{other}` (preserve|convert|discard|assignWorking)"))),
        }
    }

    /// Proofing state of a document (defaults: the working CMYK, relative colorimetric + BPC, off).
    pub fn proof(&self, doc: DocId) -> ProofView {
        self.proofs.get(&doc).cloned().unwrap_or_else(|| self.default_proof())
    }

    /// The proofing state of a document without one of its own: the working CMYK of Color Settings, relative
    /// colorimetric with black point compensation (#30841). The UI asks per frame, so the profile is the cached
    /// converter's, neither read nor copied here.
    fn default_proof(&self) -> ProofView {
        let mut setup = ProofSetup::default();
        // The default setup holds the built-in already; a converter for it would be made for nothing.
        if self.settings.working_cmyk != Builtin::CoatedCmyk.id() {
            setup.profile = Arc::clone(self.working_cmyk_converter().profile());
        }
        ProofView { setup, gamut_threshold: craft_cms::gamut::DEFAULT_THRESHOLD, ..Default::default() }
    }

    /// The revision of every document's proofing state: it moves with each change to one.
    pub fn proofs_revision(&self) -> craft_tracked::Revision {
        self.proofs.revision()
    }

    /// Borrow the document's proofing state without cloning its profile or allocating defaults.
    /// `None` means the unchanged defaults documented by [`Self::proof`].
    pub fn proof_ref(&self, doc: DocId) -> Option<&ProofView> {
        self.proofs.get(&doc)
    }

    pub(crate) fn proof_mut(&mut self, doc: DocId) -> &mut ProofView {
        // Only for a document without a state: it may read the working CMYK.
        let missing = (!self.proofs.contains_key(&doc)).then(|| self.default_proof());
        self.proofs.entry(doc).or_insert_with(|| missing.unwrap_or_default())
    }

    /// [`Self::proof_mut`] for a caller that replaces the profile: a document without a state starts from the built-in
    /// setup, so the working CMYK is not read for a profile that is thrown away.
    pub(crate) fn proof_mut_replacing(&mut self, doc: DocId) -> &mut ProofView {
        self.proofs.entry(doc).or_insert_with(|| ProofView { gamut_threshold: craft_cms::gamut::DEFAULT_THRESHOLD, ..Default::default() })
    }

    /// Forgets the proofing state of a document that closes: its file, opened again, has the same id and starts anew.
    pub(crate) fn forget_proof(&mut self, doc: DocId) {
        if self.proofs.contains_key(&doc) {
            self.proofs.remove(&doc);
        }
    }

    /// Transform from the canvas texture values (the composite, `CanvasDisplay::source`) to
    /// the monitor, including the soft proof when View › Proof Colors is on. Cached per
    /// profile pair and proof settings.
    pub fn display_transform(&self, doc: &Document) -> Result<Arc<Transform>> {
        self.display_transform_for(doc, self.main_display)
    }

    /// [`ColorState::display_transform`] to `display`'s monitor profile.
    pub fn display_transform_for(&self, doc: &Document, display: Option<u32>) -> Result<Arc<Transform>> {
        let src = self.canvas_display_for(doc, display)?.source.clone();
        let dst = self.monitor_for(display);
        // Borrowed: the canvas asks per frame, and the default proof state allocates a profile.
        let pv = self.proof_ref(doc.id).filter(|pv| pv.enabled);
        let proof = pv.map(|pv| (pv.setup.profile.content_hash(), pv.setup.intent, pv.setup.bpc, pv.setup.simulate_paper));
        let key = (src.content_hash(), dst.content_hash(), proof);
        if let Some(t) = self.display_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(t.clone());
        }
        let t = match pv {
            Some(pv) => Transform::proof(&src, &pv.setup.profile, &dst, pv.setup.intent, pv.setup.bpc, pv.setup.simulate_paper),
            None => Transform::new(&src, &dst, crate::display_color::DISPLAY_INTENT, crate::display_color::DISPLAY_BPC),
        }
        .map_err(cms_err)?;
        let t = Arc::new(t);
        let mut c = self.display_cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.len() > 32 {
            c.clear();
        }
        c.insert(key, t.clone());
        Ok(t)
    }

    /// The display transform as an `size³` RGBA 3D LUT (upload with
    /// [`Lut3d::to_rgba16f_bytes`] and apply in the canvas shader).
    pub fn display_lut(&self, doc: &Document, size: usize) -> Result<Lut3d> {
        self.display_lut_with(doc, size, true, self.main_display)
    }

    /// [`ColorState::display_lut`], with or without the 32-bit preview (exposure/gamma), for
    /// `display`.
    fn display_lut_with(&self, doc: &Document, size: usize, hdr: bool, display: Option<u32>) -> Result<Lut3d> {
        if let Some(lut) = crate::proof_sim::display_lut_with(self, doc, size, hdr, display)? {
            return Ok(lut);
        }
        let t = self.display_transform_for(doc, display)?;
        Lut3d::from_transform(&t, size).map_err(cms_err)
    }

    /// View › 32-bit Preview Options of `doc` when they change the display (a 32-bit document
    /// with a non-default exposure or gamma).
    pub fn hdr_preview(&self, doc: &Document) -> Option<crate::proof_sim::HdrPreview> {
        if crate::proof_sim::hdr_active(self, doc) { self.hdr.get(&doc.id).copied() } else { None }
    }

    /// What the canvas should do for `doc`: `None` when the canvas values go to the screen
    /// unchanged (the document's display profile matches the monitor and none of Proof Colors,
    /// Gamut Warning, a 32-bit preview and Desaturate Monitor Colors By is on), else an RGBA8 display LUT (`size`³, red fastest)
    /// mapping canvas texture values to the monitor, whose alpha is 255 where the colour is out
    /// of the proof gamut (only with Gamut Warning on).
    pub fn canvas_lut(&self, doc: &Document, size: usize) -> Result<Option<Vec<u8>>> {
        self.canvas_lut_with(doc, size, true, self.main_display)
    }

    /// [`ColorState::canvas_lut`] without the 32-bit preview, which the GPU canvas shader applies
    /// itself (see [`ColorState::hdr_preview`]) so that 32-bit values above 1.0, kept by its float
    /// texture, are exposed into range rather than clipped by the LUT's 0..1 domain.
    pub fn gpu_canvas_lut(&self, doc: &Document, size: usize) -> Result<Option<Vec<u8>>> {
        self.gpu_canvas_lut_for(doc, size, self.main_display)
    }

    /// [`ColorState::gpu_canvas_lut`] for a window on `display`.
    pub fn gpu_canvas_lut_for(&self, doc: &Document, size: usize, display: Option<u32>) -> Result<Option<Vec<u8>>> {
        self.canvas_lut_with(doc, size, false, display)
    }

    /// Accurate GPU representation of RGB matrix/TRC display transforms. Gamut warnings,
    /// proof simulations beyond profile conversion, Desaturate Monitor Colors By, and transforms
    /// containing a CLUT retain the existing 3D LUT path. The shader applies the 32-bit preview before this transform,
    /// just as it does before the display LUT.
    pub fn gpu_canvas_matrix_shaper_for(&self, doc: &Document, display: Option<u32>) -> Result<Option<craft_cms::GpuMatrixShaper>> {
        let proof = self.proof(doc.id);
        if proof.gamut_warning || (proof.enabled && proof.setup.kind != crate::proof_sim::ProofKind::Profile) {
            return Ok(None);
        }
        // Desaturate Monitor Colors (#14244) is baked into the display LUT.
        if self.settings.monitor_desaturation() > 0.0 {
            return Ok(None);
        }
        if !proof.enabled && self.canvas_display_for(doc, display)?.transform.is_none() {
            return Ok(None);
        }
        Ok(self.display_transform_for(doc, display)?.gpu_matrix_shaper())
    }

    fn canvas_lut_with(&self, doc: &Document, size: usize, hdr: bool, on: Option<u32>) -> Result<Option<Vec<u8>>> {
        let size = size.max(2);
        let pv = self.proof(doc.id);
        let display = self.canvas_display_for(doc, on)?;
        if !(pv.enabled || pv.gamut_warning || hdr && crate::proof_sim::hdr_active(self, doc)) {
            if display.desaturate <= 0.0 {
                return display.transform.as_ref().map(|t| Lut3d::from_transform(t, size).map(|l| l.to_rgba8()).map_err(cms_err)).transpose();
            }
            // Desaturate Monitor Colors (#14244): the monitor values, desaturated, even where the
            // transform is the identity.
            let lut = match &display.transform {
                Some(t) => Lut3d::from_transform(t, size),
                None => Lut3d::from_fn(size, |rgb| rgb),
            }
            .map_err(cms_err)?;
            let mut bytes = lut.to_rgba8();
            crate::display_color::desaturate_rgba8(&mut bytes, display.desaturate);
            return Ok(Some(bytes));
        }
        let lut = self.display_lut_with(doc, size, hdr, on)?;
        let mut bytes = lut.to_rgba8();
        let warn = pv.gamut_warning && !proofs_own_inks(doc, &self.document_profile(doc), &pv.setup);
        let dichromat_check = if warn { crate::proof_sim::DichromatGamut::for_kind(&display.source, pv.setup.kind, pv.gamut_threshold)? } else { None };
        let profile_check = if warn && dichromat_check.is_none() {
            Some(GamutCheck::new(&display.source, &pv.setup.profile, pv.gamut_threshold).map_err(cms_err)?)
        } else {
            None
        };
        let s = (size - 1) as f32;
        for (i, px) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let rgb = [(i % size) as f32 / s, ((i / size) % size) as f32 / s, (i / (size * size)) as f32 / s];
            let flagged = if let Some(c) = dichromat_check.as_ref() {
                c.out_of_gamut(&rgb)
            } else {
                profile_check.as_ref().is_some_and(|c| c.out_of_gamut(&rgb).unwrap_or(false))
            };
            px[3] = if flagged { 255 } else { 0 };
        }
        // Desaturate Monitor Colors (#14244) after Proof Colors, on the monitor values; the gamut
        // warning's alpha stays.
        crate::display_color::desaturate_rgba8(&mut bytes, display.desaturate);
        Ok(Some(bytes))
    }
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Value::Object(a), Value::Object(b)) = (&mut a, b) {
        a.extend(b);
    }
    a
}

pub(crate) fn cms_err(e: craft_cms::CmsError) -> EngineError {
    EngineError::Other(format!("colour management: {e}"))
}

// ------------------------------------------------------------------ profiles

/// ICC colour space of a document mode.
pub fn mode_space(mode: ColorMode) -> ColorSpace {
    match mode {
        ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone => ColorSpace::Gray,
        ColorMode::Cmyk => ColorSpace::Cmyk,
        ColorMode::Lab => ColorSpace::Lab,
        _ => ColorSpace::Rgb,
    }
}

fn space_mode(cs: ColorSpace) -> Option<ColorMode> {
    Some(match cs {
        ColorSpace::Rgb => ColorMode::Rgb,
        ColorSpace::Gray => ColorMode::Grayscale,
        ColorSpace::Cmyk => ColorMode::Cmyk,
        ColorSpace::Lab => ColorMode::Lab,
        _ => return None,
    })
}

/// Working (default) profile of a mode.
pub fn working_profile(mode: ColorMode) -> Arc<Profile> {
    Arc::new(craft_cms::builtin::default_for(mode_space(mode)).unwrap_or(Builtin::Srgb.profile()).clone())
}

/// Resolve an export copy's working profile under the session's existing profile-read gate.
/// The actual spec is authorized so an implicit working space cannot hide an ICC path.
pub(crate) fn export_working_profile(s: &Session, mode: ColorMode) -> Result<Arc<Profile>> {
    let _authorization = crate::jobs::render_authorization_scope(s.authorize);
    if let Some(spec) = s.color().settings.working_spec(mode_space(mode)) {
        crate::jobs::authorize_render_command("edit.profileInfo", &json!({"profile": spec}))?;
    }
    s.color().await_working(None, mode);
    Ok(s.color().working(mode))
}

/// An explicit profile request of the export command `id` (Artboards to Files or Layer Comps to Files) for a format that
/// can carry these colours.
pub(crate) fn artboard_export_embeds_working_icc(id: &str, p: &Value) -> bool {
    if p.get("iccProfile").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let format = p.get("format").and_then(Value::as_str).unwrap_or("png").trim_start_matches('.').to_ascii_lowercase();
    match format.as_str() {
        // The layered formats have their own writer. PNG-24 uses the ordinary PNG writer.
        "psd" | "psb" => true,
        // Layer Comps to Files embeds the profile in its PNG-8 and PDF files (#13949); Artboards to Files doesn't.
        "pdf" | "png8" | "png-8" => id == "file.export.layerCompsToFiles",
        "png24" | "png-24" => photocraft_codecs::Format::Png.caps().write,
        // FileType::of allows a plain extension, not a filename or a path.
        ext if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => photocraft_codecs::from_extension(ext).is_some_and(|format| {
            let caps = format.caps();
            caps.write && caps.icc
        }),
        _ => false,
    }
}

/// Refuse an export's implicit profile read before dispatch drops a floating selection.
pub(crate) fn check_export_working_profile(s: &Session, id: &str, p: &Value) -> Result<()> {
    if !matches!(
        id,
        "file.export.layersToFiles"
            | "file.export.artboardsToFiles"
            | "file.export.layerCompsToFiles"
            | "file.export.saveForWebLegacy"
            | "file.export.quickExport"
    ) {
        return Ok(());
    }
    let Some(st) = s.active() else { return Ok(()) };
    let doc = &st.doc;
    if doc.icc_profile.is_some() || !matches!(doc.mode, ColorMode::Rgb | ColorMode::Grayscale) {
        return Ok(());
    }
    let needed = match id {
        "file.export.layersToFiles" => p.get("iccProfile").and_then(Value::as_bool) == Some(true),
        "file.export.artboardsToFiles" | "file.export.layerCompsToFiles" => artboard_export_embeds_working_icc(id, p),
        "file.export.saveForWebLegacy" if doc.mode == ColorMode::Rgb => {
            let settings = crate::web_cmds::WebSettings::from_params(p, id)?;
            settings.embed_icc && !settings.convert_to_srgb
        }
        "file.export.quickExport" if doc.mode == ColorMode::Rgb => {
            let prefs = s.prefs().export.clone();
            let path =
                p.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()).map(str::to_owned).or_else(|| crate::web_cmds::quick_export_target(s));
            let format = path.map(|path| {
                crate::file_cmds::extension(&path).unwrap_or_else(|| {
                    serde_json::to_value(prefs.quick_export_format).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default()
                })
            });
            !prefs.convert_to_srgb && format.as_deref() == Some("webp")
        }
        _ => false,
    };
    if needed {
        export_working_profile(s, doc.mode)?;
    }
    Ok(())
}

/// Parses ICC bytes, caching by allocation so repeated lookups for the same document are free.
pub fn profile_from_bytes(bytes: &Arc<Vec<u8>>) -> std::result::Result<Arc<Profile>, craft_cms::CmsError> {
    type Cache = Mutex<Vec<(Weak<Vec<u8>>, Arc<Profile>)>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.retain(|(w, _)| w.strong_count() > 0);
        if let Some((_, p)) = c.iter().find(|(w, _)| w.as_ptr() == Arc::as_ptr(bytes)) {
            return Ok(p.clone());
        }
    }
    let p = Arc::new(Profile::parse(bytes)?);
    cache.lock().unwrap_or_else(|e| e.into_inner()).push((Arc::downgrade(bytes), p.clone()));
    Ok(p)
}

/// The document's embedded profile, when it parses and fits its mode.
pub fn embedded_profile(doc: &Document) -> Option<Arc<Profile>> {
    doc.icc_profile.as_ref().and_then(|b| profile_from_bytes(b).ok()).filter(|p| p.color_space == mode_space(doc.mode))
}

/// The document's profile: its embedded profile when it parses and matches the mode,
/// otherwise the mode's working profile.
pub fn document_profile(doc: &Document) -> Arc<Profile> {
    doc.icc_profile
        .as_ref()
        .and_then(|b| profile_from_bytes(b).ok())
        .filter(|p| p.color_space == mode_space(doc.mode))
        .unwrap_or_else(|| working_profile(doc.mode))
}

/// A swatch colour (straight RGB in the RGB working space, as the foreground and background hold
/// it) as the active document takes it. In a Grayscale document that is the colour's gray with the
/// sRGB tone curve (sGray), through `craft-cms` (relative colorimetric with black point
/// compensation), returned as equal R, G and B so the pixel conversion keeps it: RGB 0,200,0
/// becomes gray 172, as the reference paints it (173, measured), not its Rec.601 luma 117 (#11940).
/// Pixel conversions such as Image › Mode › Grayscale use the document's profile instead (153 with Dot
/// Gain 20 %), and so does the Eraser on locked pixels ([`eraser_swatch_in_doc`], #28504). Other
/// modes, and a failed conversion, keep the colour. So do Grayscale documents outside the default
/// gray working space, which #11940 did not measure: a Working Gray other than Dot Gain 20 %, or a
/// document tagged with a gray profile other than that one. An 8-bit Monotone document (one ink)
/// takes the colour's gray with a gamma 2.2 curve instead, which fits the reference's values there
/// (RGB 200,30,30 / 30,30,200 / 140,140,140 become 104 / 64 / 139; sGray gives 104 / 61 / 140),
/// not its luma 81 (#17478). Duotones with more inks and 16-bit Duotones were not measured.
pub fn swatch_in_doc(s: &Session, c: [f32; 4]) -> [f32; 4] {
    SwatchGray::of(s).and_then(|gray| gray.convert(c)).unwrap_or(c)
}

/// The conversion [`swatch_in_doc`] makes in the active document, for many colours or after the session is borrowed.
#[derive(Clone)]
pub struct SwatchGray(Arc<craft_cms::Transform>);

impl SwatchGray {
    /// `None` where [`swatch_in_doc`] keeps every colour.
    pub fn of(s: &Session) -> Option<Self> {
        let (st, target) = s.active().and_then(|st| swatch_gray(&st.doc).map(|t| (st, t)))?;
        let default_gray = Builtin::DotGain20Compat;
        if s.color().settings.working_gray != default_gray.id() || document_profile(&st.doc).content_hash() != default_gray.profile().content_hash() {
            return None;
        }
        Self::to(&working_profile(ColorMode::Rgb), target.profile())
    }

    /// The conversion from the RGB space `rgb` to the gray profile `target`.
    fn to(rgb: &Arc<Profile>, target: &Profile) -> Option<Self> {
        Self::to_with(rgb, target, Intent::RelativeColorimetric, true)
    }

    /// [`Self::to`] with the rendering intent and Black Point Compensation of the caller.
    fn to_with(rgb: &Arc<Profile>, target: &Profile, intent: Intent, bpc: bool) -> Option<Self> {
        let opts = craft_cms::TransformOptions { intent, bpc, ..Default::default() };
        craft_cms::cached(rgb, &Arc::new(target.clone()), opts).ok().map(Self)
    }

    /// `c` as equal R, G and B with its alpha; `None` when the conversion fails.
    pub fn convert(&self, c: [f32; 4]) -> Option<[f32; 4]> {
        let mut out = [0.0f32; 16];
        self.0.eval(&[c[0], c[1], c[2]], &mut out).ok()?;
        let g = out[0];
        g.is_finite().then(|| {
            let g = g.clamp(0.0, 1.0);
            [g, g, g, c[3]]
        })
    }
}

/// The background colour as the Eraser paints it where it can't remove opacity (the Background, a layer with locked
/// transparency). In an 8-bit Grayscale document (#28504), and an 8-bit Duotone document with one or two inks
/// (#28503), that is the colour's gray in the document's gray profile (Working Gray when untagged): RGB 0,200,0 becomes
/// 171 with Gray Gamma 2.2 and 153 with Dot Gain 20 %, whatever the inks (measured). Every other document, including
/// the unmeasured three and four inks and deeper Grayscale and Duotone, takes [`swatch_in_doc`], as Edit › Fill does.
/// So does an automation session whose working space here is a profile file, which it may not read (see
/// [`ColorState::working_reads_file`]).
pub fn eraser_swatch_in_doc(s: &Session, c: [f32; 4]) -> [f32; 4] {
    s.active()
        .filter(|st| {
            let measured_mode = match st.doc.mode {
                ColorMode::Grayscale => true,
                ColorMode::Duotone => st.doc.duotone.as_ref().is_some_and(|d| matches!(d.inks.len(), 1 | 2)),
                _ => false,
            };
            measured_mode && st.doc.depth == SampleType::U8
        })
        .and_then(|st| {
            let embedded = embedded_profile(&st.doc);
            let reads_file = |mode| s.authorize.is_some() && s.color().working_reads_file(None, mode);
            if reads_file(ColorMode::Rgb) || (embedded.is_none() && reads_file(ColorMode::Grayscale)) {
                return None;
            }
            let gray = embedded.unwrap_or_else(|| s.color().working(ColorMode::Grayscale));
            swatch_to_gray(&s.color().working(ColorMode::Rgb), &gray, c)
        })
        .unwrap_or_else(|| swatch_in_doc(s, c))
}

/// A swatch colour's gray with the sRGB tone curve (sGray), the conversion [`swatch_in_doc`] makes in a Grayscale
/// document, as equal R, G and B. None outside the default Working Gray (Dot Gain 20 %) or when the conversion fails.
pub fn swatch_sgray(s: &Session, c: [f32; 4]) -> Option<[f32; 4]> {
    if s.color().settings.working_gray != Builtin::DotGain20Compat.id() {
        return None;
    }
    swatch_to_gray(&working_profile(ColorMode::Rgb), Builtin::SGray.profile(), c)
}

/// A swatch colour of the RGB space `rgb` converted to the gray profile `target` (relative colorimetric with black
/// point compensation), as equal R, G and B; None when the conversion fails.
fn swatch_to_gray(rgb: &Arc<Profile>, target: &Profile, c: [f32; 4]) -> Option<[f32; 4]> {
    SwatchGray::to(rgb, target)?.convert(c)
}

/// [`swatch_to_gray`] with the rendering intent and Black Point Compensation Convert to Profile takes from Color
/// Settings, so a new Grayscale Background matches converting the same RGB Background.
pub(crate) fn swatch_to_gray_in_session(s: &Session, rgb: &Arc<Profile>, target: &Profile, c: [f32; 4]) -> Option<[f32; 4]> {
    let settings = &s.color().settings;
    SwatchGray::to_with(rgb, target, settings.intent(), settings.bpc)?.convert(c)
}

/// The gray [`swatch_in_doc`] converts swatches to: sGray in Grayscale, gamma 2.2 in 8-bit Monotone.
fn swatch_gray(doc: &Document) -> Option<Builtin> {
    match doc.mode {
        ColorMode::Grayscale => Some(Builtin::SGray),
        ColorMode::Duotone if doc.depth == SampleType::U8 && doc.duotone.as_ref().is_some_and(|d| d.inks.len() == 1) => Some(Builtin::GrayGamma22),
        _ => None,
    }
}

/// Profile describing the compositor's RGB output for this document (see the module docs).
pub fn composite_profile(doc: &Document) -> Arc<Profile> {
    match mode_space(doc.mode) {
        ColorSpace::Rgb => document_profile(doc),
        ColorSpace::Gray => {
            let p = document_profile(doc);
            // sGray is a TRC profile, so its RGB view always exists; sRGB is the last resort.
            p.gray_as_rgb().or_else(|| Builtin::SGray.profile().gray_as_rgb()).map(Arc::new).unwrap_or_else(|| Arc::new(Builtin::Srgb.profile().clone()))
        }
        _ => Arc::new(Builtin::Srgb.profile().clone()),
    }
}

/// The working space `spec` asks for, with `None` and "working" meaning that of `mode`; `None` for any other spec.
fn working_space_named(spec: Option<&str>, mode: ColorMode) -> Option<ColorSpace> {
    Some(match spec {
        None | Some("working" | "default") => mode_space(mode),
        Some("working-rgb" | "workingRgb") => ColorSpace::Rgb,
        Some("working-cmyk" | "workingCmyk") => ColorSpace::Cmyk,
        Some("working-gray" | "workingGray") => ColorSpace::Gray,
        Some(_) => return None,
    })
}

/// Minimum and maximum gamma accepted for a custom working RGB profile (#28191).
pub const MIN_CUSTOM_RGB_GAMMA: f64 = 0.75;
pub const MAX_CUSTOM_RGB_GAMMA: f64 = 3.00;

/// Prefix of the canonical string form of [`CustomRgb`] stored in [`ColorSettings::working_rgb`].
/// Uses `;` rather than `:` or `/` so automation path checks never mistake it for a filesystem path.
const CUSTOM_RGB_PREFIX: &str = "custom-rgb;";

/// Minimum twice-area (`|det|`) of the CIE xy primary triangle, refusing collinear or
/// nearly-collinear primaries that yield an ill-conditioned RGB-to-XYZ matrix (sRGB is ~0.224).
const MIN_CUSTOM_RGB_PRIMARY_AREA2: f64 = 1e-4;

/// Characters percent-encoded in a canonical `custom-rgb;` name (everything except RFC 3986
/// unreserved ASCII: `A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`).
const CUSTOM_RGB_NAME_ENCODE_SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// A custom working RGB space defined by a name, a single gamma for all three channels
/// (`0.75..=3.00`, two decimals), a white point chromaticity `(x, y)` and red, green, blue
/// primary chromaticities (`0..=1`, `y > 0`, four decimals, `x + y <= 1`) (#28191).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomRgb {
    pub name: String,
    pub gamma: f64,
    pub white: [f64; 2],
    pub red: [f64; 2],
    pub green: [f64; 2],
    pub blue: [f64; 2],
}

fn is_custom_rgb_spec(spec: &str) -> bool {
    spec.starts_with(CUSTOM_RGB_PREFIX)
}

fn decode_custom_rgb_name(encoded: &str) -> std::result::Result<String, String> {
    let bytes = encoded.as_bytes();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let valid = bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
            if !valid {
                return Err(format!("custom RGB `name` has invalid escape in `{encoded}`"));
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .map(std::borrow::Cow::into_owned)
        .map_err(|_| format!("custom RGB `name` is not valid UTF-8 in `{encoded}`"))
}

fn validate_custom_rgb_point(label: &str, xy: [f64; 2]) -> std::result::Result<[f64; 2], String> {
    let [x, y] = xy;
    if !(x.is_finite() && (0.0..=1.0).contains(&x)) {
        return Err(format!("custom RGB `{label}` x ({x}) must be in 0..1"));
    }
    if !(y.is_finite() && (0.0..=1.0).contains(&y)) {
        return Err(format!("custom RGB `{label}` y ({y}) must be in 0..1"));
    }
    if x + y > 1.0 {
        return Err(format!("custom RGB `{label}` ({x}, {y}) has x + y > 1"));
    }
    if y <= 0.0 {
        return Err(format!("custom RGB `{label}` y ({y}) must be greater than 0"));
    }
    let ix = (x * 10_000.0).round() as i64;
    let iy = (y * 10_000.0).round() as i64;
    if iy <= 0 {
        return Err(format!("custom RGB `{label}` y ({y}) must be greater than 0"));
    }
    if ix + iy > 10_000 {
        return Err(format!("custom RGB `{label}` ({x}, {y}) has x + y > 1"));
    }
    Ok([ix as f64 / 10_000.0, iy as f64 / 10_000.0])
}

fn parse_point_json(obj: &serde_json::Map<String, Value>, label: &str) -> std::result::Result<[f64; 2], String> {
    let Some(v) = obj.get(label) else {
        return Err(format!("custom RGB is missing `{label}`"));
    };
    match v {
        Value::Array(arr) if arr.len() == 2 => {
            let x = arr.first().and_then(Value::as_f64).ok_or_else(|| format!("custom RGB `{label}` x must be a number"))?;
            let y = arr.get(1).and_then(Value::as_f64).ok_or_else(|| format!("custom RGB `{label}` y must be a number"))?;
            Ok([x, y])
        }
        Value::Object(m) => {
            let x = m.get("x").and_then(Value::as_f64).ok_or_else(|| format!("custom RGB `{label}` x must be a number"))?;
            let y = m.get("y").and_then(Value::as_f64).ok_or_else(|| format!("custom RGB `{label}` y must be a number"))?;
            Ok([x, y])
        }
        other => Err(format!("custom RGB `{label}` must be [x, y] or {{\"x\": x, \"y\": y}} (got {other})")),
    }
}

fn parse_point_spec(label: &str, raw: &str) -> std::result::Result<[f64; 2], String> {
    let Some((xs, ys)) = raw.split_once(',') else {
        return Err(format!("custom RGB `{label}` ({raw}) must be `x,y`"));
    };
    let x = xs.parse::<f64>().map_err(|_| format!("custom RGB `{label}` x ({xs}) is not a number"))?;
    let y = ys.parse::<f64>().map_err(|_| format!("custom RGB `{label}` y ({ys}) is not a number"))?;
    Ok([x, y])
}

impl CustomRgb {
    /// Checks all bounds, geometry and rounding, returning the canonical rounded values.
    pub fn validated(&self) -> std::result::Result<Self, String> {
        if self.name.trim().is_empty() {
            return Err("custom RGB `name` must not be empty".into());
        }
        if !(self.gamma.is_finite() && (MIN_CUSTOM_RGB_GAMMA..=MAX_CUSTOM_RGB_GAMMA).contains(&self.gamma)) {
            return Err(format!("custom RGB `gamma` ({}) must be in {MIN_CUSTOM_RGB_GAMMA:.2}..{MAX_CUSTOM_RGB_GAMMA:.2}", self.gamma));
        }
        let gamma = (self.gamma * 100.0).round() / 100.0;
        let white = validate_custom_rgb_point("white", self.white)?;
        let red = validate_custom_rgb_point("red", self.red)?;
        let green = validate_custom_rgb_point("green", self.green)?;
        let blue = validate_custom_rgb_point("blue", self.blue)?;
        for ((n1, p1), (n2, p2)) in [(("red", red), ("green", green)), (("red", red), ("blue", blue)), (("green", green), ("blue", blue))] {
            if (p1[0] - p2[0]).abs() < 1e-9 && (p1[1] - p2[1]).abs() < 1e-9 {
                return Err(format!("custom RGB primaries `{n1}` and `{n2}` are equal ({:.4}, {:.4})", p1[0], p1[1]));
            }
        }
        let area2 = (green[0] - red[0]) * (blue[1] - red[1]) - (green[1] - red[1]) * (blue[0] - red[0]);
        if !area2.is_finite() || area2.abs() < MIN_CUSTOM_RGB_PRIMARY_AREA2 {
            return Err(format!(
                "custom RGB primaries red ({:.4}, {:.4}), green ({:.4}, {:.4}), blue ({:.4}, {:.4}) are collinear or form a degenerate triangle",
                red[0], red[1], green[0], green[1], blue[0], blue[1]
            ));
        }
        // Barycentric coordinates of white in the triangle (red, green, blue).
        // Strict interior ensures all three primary scale factors are strictly positive.
        let denom = (green[1] - blue[1]) * (red[0] - blue[0]) + (blue[0] - green[0]) * (red[1] - blue[1]);
        let u = ((green[1] - blue[1]) * (white[0] - blue[0]) + (blue[0] - green[0]) * (white[1] - blue[1])) / denom;
        let v = ((blue[1] - red[1]) * (white[0] - blue[0]) + (red[0] - blue[0]) * (white[1] - blue[1])) / denom;
        let t = 1.0 - u - v;
        if !(u.is_finite() && v.is_finite() && t.is_finite() && u > 1e-9 && v > 1e-9 && t > 1e-9) {
            return Err(format!("custom RGB `white` ({:.4}, {:.4}) is outside the triangle of the primaries", white[0], white[1]));
        }
        Ok(Self { name: self.name.clone(), gamma, white, red, green, blue })
    }

    /// Builds the generated RGB display profile (D50-adapted colorant matrix and one gamma curve
    /// for all three channels, our own copyright text, description equal to `name`).
    pub fn build_profile(&self) -> std::result::Result<Profile, String> {
        let c = self.validated()?;
        let white_xyz = craft_cms::math::xy_to_xyz(c.white);
        if !white_xyz.iter().all(|v| v.is_finite() && *v > 0.0) {
            return Err(format!("custom RGB `white` ({:.4}, {:.4}) does not give a finite positive XYZ white point", c.white[0], c.white[1]));
        }
        let is_d50 = (white_xyz[0] - craft_cms::math::D50[0]).abs() < 1e-4
            && (white_xyz[1] - craft_cms::math::D50[1]).abs() < 1e-4
            && (white_xyz[2] - craft_cms::math::D50[2]).abs() < 1e-4;
        if !is_d50 && craft_cms::math::bradford_checked(white_xyz, craft_cms::math::D50).is_none() {
            return Err(format!("custom RGB `white` ({:.4}, {:.4}) cannot be chromatically adapted to D50", c.white[0], c.white[1]));
        }
        let source_matrix = craft_cms::math::rgb_to_xyz_matrix(c.red, c.green, c.blue, white_xyz)
            .ok_or_else(|| format!("custom RGB primaries and `white` ({:.4}, {:.4}) do not produce a finite invertible matrix", c.white[0], c.white[1]))?;
        if !source_matrix.iter().flatten().all(|v| v.is_finite()) {
            return Err(format!("custom RGB primaries and `white` ({:.4}, {:.4}) produce a non-finite matrix", c.white[0], c.white[1]));
        }
        let trc = craft_cms::Curve::Gamma(c.gamma);
        let mut profile = Profile::from_source_matrix(white_xyz, source_matrix, [trc.clone(), trc.clone(), trc])
            .map_err(|e| format!("custom RGB `{}` cannot build a valid ICC profile: {e}", c.name))?;
        profile.description = c.name;
        profile.copyright = craft_cms::builtin::COPYRIGHT.into();
        Ok(profile.with_encoded_bytes())
    }

    /// Parses and validates a custom RGB JSON object from `edit.colorSettings`.
    pub fn from_json(v: &Value) -> std::result::Result<Self, String> {
        let Some(obj) = v.as_object() else {
            return Err(format!("custom RGB must be a JSON object (got {v})"));
        };
        let name = obj.get("name").and_then(Value::as_str).ok_or_else(|| "custom RGB is missing `name` string".to_string())?.to_string();
        let gamma = obj.get("gamma").and_then(Value::as_f64).ok_or_else(|| "custom RGB `gamma` must be a number".to_string())?;
        let white = parse_point_json(obj, "white")?;
        let red = parse_point_json(obj, "red")?;
        let green = parse_point_json(obj, "green")?;
        let blue = parse_point_json(obj, "blue")?;
        Self { name, gamma, white, red, green, blue }.validated()
    }

    /// Canonical string representation stored in [`ColorSettings::working_rgb`].
    pub fn to_spec(&self) -> String {
        format!(
            "{CUSTOM_RGB_PREFIX}name={};gamma={:.2};white={:.4},{:.4};red={:.4},{:.4};green={:.4},{:.4};blue={:.4},{:.4}",
            percent_encoding::utf8_percent_encode(&self.name, CUSTOM_RGB_NAME_ENCODE_SET),
            self.gamma,
            self.white[0],
            self.white[1],
            self.red[0],
            self.red[1],
            self.green[0],
            self.green[1],
            self.blue[0],
            self.blue[1],
        )
    }

    /// Parses and validates a canonical `custom-rgb;...` spec string.
    pub fn from_spec(spec: &str) -> std::result::Result<Self, String> {
        let Some(body) = spec.strip_prefix(CUSTOM_RGB_PREFIX) else {
            return Err(format!("not a custom RGB spec: `{spec}`"));
        };
        let (mut name, mut gamma, mut white, mut red, mut green, mut blue) = (None, None, None, None, None, None);
        for part in body.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                return Err(format!("malformed custom RGB field `{part}`"));
            };
            match k {
                "name" if name.is_none() => name = Some(decode_custom_rgb_name(v)?),
                "gamma" if gamma.is_none() => gamma = Some(v.parse::<f64>().map_err(|_| format!("custom RGB `gamma` ({v}) is not a number"))?),
                "white" if white.is_none() => white = Some(parse_point_spec("white", v)?),
                "red" if red.is_none() => red = Some(parse_point_spec("red", v)?),
                "green" if green.is_none() => green = Some(parse_point_spec("green", v)?),
                "blue" if blue.is_none() => blue = Some(parse_point_spec("blue", v)?),
                _ => return Err(format!("unexpected or duplicate custom RGB field `{k}`")),
            }
        }
        let custom = Self {
            name: name.ok_or_else(|| "custom RGB spec is missing `name`".to_string())?,
            gamma: gamma.ok_or_else(|| "custom RGB spec is missing `gamma`".to_string())?,
            white: white.ok_or_else(|| "custom RGB spec is missing `white`".to_string())?,
            red: red.ok_or_else(|| "custom RGB spec is missing `red`".to_string())?,
            green: green.ok_or_else(|| "custom RGB spec is missing `green`".to_string())?,
            blue: blue.ok_or_else(|| "custom RGB spec is missing `blue`".to_string())?,
        };
        custom.validated()
    }
}

/// Whether [`resolve_profile`] reads `spec` from the filesystem. A built-in's id, alias or description never is, also
/// one holding a path separator, so nothing on disk is asked about it.
fn spec_is_path(spec: &str) -> bool {
    if is_custom_rgb_spec(spec) {
        return false;
    }
    let lower = spec.to_ascii_lowercase();
    Builtin::from_id(spec).is_none() && (lower.ends_with(".icc") || lower.ends_with(".icm") || spec.contains('/') || spec.contains('\\'))
}

/// The [`FileStamp`] of the file at `path`, when it can be seen.
fn stamp_of(path: &str) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Resolves a profile parameter: a built-in id/alias/description, `"working"` (with `mode`),
/// `"document"`, a `custom-rgb;...` spec, or a path to an `.icc`/`.icm` file.
pub fn resolve_profile(spec: &str, doc: Option<&Document>, mode: Option<ColorMode>) -> Result<Arc<Profile>> {
    match spec {
        "working" | "default" => {
            let m = mode.or(doc.map(|d| d.mode)).unwrap_or(ColorMode::Rgb);
            return Ok(working_profile(m));
        }
        "working-cmyk" | "workingCmyk" => return Ok(working_profile(ColorMode::Cmyk)),
        "working-rgb" | "workingRgb" => return Ok(working_profile(ColorMode::Rgb)),
        "working-gray" | "workingGray" => return Ok(working_profile(ColorMode::Grayscale)),
        "document" => return doc.map(document_profile).ok_or(EngineError::NoDocument),
        _ => {}
    }
    if let Some(b) = Builtin::from_id(spec) {
        return Ok(Arc::new(b.profile().clone()));
    }
    if is_custom_rgb_spec(spec) {
        let custom = CustomRgb::from_spec(spec).map_err(EngineError::Other)?;
        return custom.build_profile().map(Arc::new).map_err(EngineError::Other);
    }
    if spec_is_path(spec) {
        // Regular files only: a device or FIFO path would be read until it ends, which it never does.
        let bytes = crate::file_cmds::read_file(spec).map_err(|e| EngineError::Other(format!("cannot read profile `{spec}`: {e}")))?;
        return Profile::parse(&bytes).map(Arc::new).map_err(cms_err);
    }
    let ids: Vec<&str> = Builtin::ALL.iter().map(|b| b.id()).collect();
    Err(EngineError::Other(format!("unknown profile `{spec}` (built-ins: {}, or a path to an .icc file)", ids.join(", "))))
}

/// Whether `doc` is a 32-bit document in linear sRGB or linear gray (`embedded`), which every open policy leaves as it is.
pub fn opens_linear(doc: &Document, embedded: &Profile) -> bool {
    doc.depth == SampleType::F32 && (embedded.same_colors(Builtin::LinearSrgb.profile()) || embedded.same_colors(craft_cms::builtin::linear_gray()))
}

fn intent_param(p: &Value) -> Result<Intent> {
    intent_or(p, Intent::RelativeColorimetric)
}

fn intent_or(p: &Value, default: Intent) -> Result<Intent> {
    match p.get("intent").and_then(Value::as_str) {
        None => Ok(default),
        Some(s) => Intent::parse(s).ok_or_else(|| EngineError::Other(format!("unknown intent `{s}` (perceptual|relative|saturation|absolute)"))),
    }
}

fn bool_param(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}

fn profile_json(p: &Profile) -> Value {
    json!({
        "description": p.description,
        "colorSpace": format!("{:?}", p.color_space),
        "class": format!("{:?}", p.class),
        "version": format!("{}.{}", p.version.0, p.version.1 >> 4),
        "bytes": p.to_bytes().len(),
        "lut": p.a2b.iter().any(Option::is_some),
        "intents": Intent::ALL.iter().filter(|i| p.supports_intent(**i, false)).map(|i| i.id()).collect::<Vec<_>>(),
    })
}

// ------------------------------------------------------------------ conversion

/// Converts one surface's colour channels with `t` into `to` (alpha copied). Surfaces whose
/// model is not `from` fall back to the generic per-pixel conversion.
pub fn convert_surface(s: &Surface, from: ColorMode, to: PixelFormat, t: &Transform) -> Surface {
    let sf = s.format();
    if sf.mode != from || t.inputs() != sf.mode.color_channels() || t.outputs() != to.mode.color_channels() || sf.alpha != to.alpha {
        return s.convert(to);
    }
    let (ss, ds) = (sf.channels(), to.channels());
    let to = PixelFormat { sample: sf.sample, ..to };
    // Default (untouched) pixel.
    let dp = s.default_pixel();
    let mut dpo = vec![0.0f32; ds];
    // The channel counts were matched to the transform above, so neither conversion below is refused.
    let _ = t.convert_f32(&dp, ss, &mut dpo, ds, true);
    let mut out = Surface::with_default(to, &dpo);
    // Convert every distinct tile once, in one parallel pass into a staging buffer, then store
    // them. Coordinates that share a tile (a filled background) share the converted one (#4531).
    let mut distinct: Vec<std::sync::Arc<photocraft_raster::Tile>> = Vec::new();
    let mut slot: std::collections::HashMap<*const photocraft_raster::Tile, usize> = std::collections::HashMap::new();
    let tiles: Vec<(photocraft_geom::TileCoord, usize)> = s
        .tiles()
        .map(|(c, tile)| {
            let i = *slot.entry(std::sync::Arc::as_ptr(tile)).or_insert_with(|| {
                distinct.push(tile.clone());
                distinct.len() - 1
            });
            (*c, i)
        })
        .collect();
    let tile_px = (photocraft_geom::TILE_SIZE * photocraft_geom::TILE_SIZE) as usize;
    let dst_len = tile_px * to.bytes_per_pixel();
    let kind = match sf.sample {
        SampleType::U8 => SampleKind::U8,
        SampleType::U16 => SampleKind::U16,
        SampleType::F32 => SampleKind::F32,
    };
    let mut converted = Vec::with_capacity(distinct.len());
    for batch in distinct.chunks(32) {
        let mut staging = vec![0u8; dst_len * batch.len()];
        {
            let sources: Vec<_> = batch.iter().map(|tile| tile.bytes()).collect();
            let jobs: Vec<(&[u8], &mut [u8])> = sources.iter().map(|bytes| &**bytes).zip(staging.chunks_mut(dst_len.max(1))).collect();
            let _ = t.convert_bytes_many(kind, jobs, ss, ds, true);
        }
        for bytes in staging.chunks(dst_len.max(1)) {
            let coord = photocraft_geom::TileCoord::new(0, 0);
            let mut surface = Surface::new(to);
            surface.tile_mut(coord).bytes_mut().copy_from_slice(bytes);
            converted.push(surface.tile(coord).cloned());
        }
    }
    for (coord, index) in tiles {
        if let Some(Some(tile)) = converted.get(index) {
            out.put_tiles([(coord, tile.clone())]);
        }
    }
    out
}

/// How a conversion that leaves CMYK first separates a gradient's RGB stops (#28530): with the
/// document's own profile, or with the built-in one when it has none.
pub struct Separation(Option<Arc<CmykSpace>>);

impl Separation {
    /// `None` when `doc` isn't CMYK or stays it: between two CMYK profiles the stops stay RGB, and the
    /// new profile separates them.
    pub fn leaving(doc: &Document, to: ColorMode) -> Option<Self> {
        (doc.mode == ColorMode::Cmyk && to != ColorMode::Cmyk).then(|| Self(photocraft_compose::cmyk_space(doc)))
    }
}

/// Converts every colour the model holds (fill, text, shape and effect colours, type styles) of
/// `doc` from `from` to `to` through `t`, so those colours follow the pixels when `doc` is
/// retagged. Preserved PSD blocks describing colours in the old mode no longer apply.
pub(crate) fn convert_model_colors(doc: &mut Document, from: ColorMode, to: ColorMode, t: &Transform) {
    let separation = Separation::leaving(doc, to);
    for l in &mut doc.layers {
        convert_layer_colors(l, from, separation.as_ref(), &mut |c| convert_color(c, from, to, t));
    }
    convert_style_colors(&mut doc.text_styles, from, &mut |c| convert_color(c, from, to, t));
}

/// Converts a colour value that is in `from` (the document's old mode) to the new mode.
fn convert_color(c: &mut Color, from: ColorMode, to: ColorMode, t: &Transform) {
    photocraft_color::convert::convert_color_with_transform(c, from, to, t);
}

/// Type keeps the RGB colour it was given in a Grayscale document, which draws it as a gray. That
/// gray is what converts with the pixels: the RGB colour would come back on the next edit (#27090).
fn drawn_type_color(c: &mut Color, from: ColorMode) {
    if from == ColorMode::Grayscale {
        *c = c.in_mode(from);
    }
}

/// The record of the gray before widening (`Document::gray_before_linear`) while it still describes
/// `doc`: a Grayscale document in 32 bits whose profile is still the linear tag widening wrote.
pub(crate) fn widened_gray_record(doc: &Document) -> Option<&photocraft_doc::GrayBeforeLinear> {
    doc.gray_before_linear
        .as_ref()
        .filter(|before| doc.mode == ColorMode::Grayscale && doc.depth == SampleType::F32 && doc.icc_profile.as_ref() == Some(&before.linear))
}

/// The gray a [`widened_gray_record`] names: its colours are in it. A record that is not a gray
/// profile reads as narrowing's stand-in, the default transfer's Dot Gain 20%.
pub(crate) fn recorded_gray_profile(before: &photocraft_doc::GrayBeforeLinear) -> Arc<Profile> {
    profile_from_bytes(&before.own).ok().filter(|p| p.color_space == ColorSpace::Gray).unwrap_or_else(|| Arc::new(Builtin::DotGain20Compat.profile().clone()))
}

/// How the fill, text, shape and effect colours of a widened Grayscale document convert, when that
/// differs from the pixels' transform (#29778). Those colours are in the gray the document had
/// before widening (`Document::gray_before_linear`), not in the linear tag its pixels are in:
/// - A document that leaves Grayscale for `dst` converts them from that gray, as narrowing reads
///   them ([`crate::image_cmds`]'s `convert_gray_model_colours`) and as they would without the step
///   through 32 bits. The record ends here: the document no longer holds gray colours for it to
///   describe. `dst` being linear is not measured: the pixels' transform converts them, as before.
/// - `dst_colours` is the gray the colours of a widened Grayscale destination are in, when `dst` is
///   its linear tag (copied layers landing in it): they land in that gray, not in the tag. Copies
///   from a widened RGB document come from the encoded variant of its tag, as its colours are
///   encoded at every depth.
///
/// `src` is the profile the pixels convert from. The record is dropped only once the transform is
/// made, so a failure leaves the document as it was. `None` (the pixels' transform converts the
/// colours, as before) for every other document, and for a gray destination of no record.
fn widened_gray_colour_transform(
    doc: &mut Document,
    src: &Profile,
    dst: &Profile,
    dst_colours: Option<&Profile>,
    intent: Intent,
    bpc: bool,
) -> Result<Option<Transform>> {
    if dst_colours.is_none() && space_mode(dst.color_space) == Some(ColorMode::Grayscale) {
        return Ok(None);
    }
    let linear_dst = dst.trc.as_ref().is_some_and(|t| t.iter().all(craft_cms::Curve::is_identity));
    let from_record = widened_gray_record(doc).filter(|_| dst_colours.is_some() || !linear_dst).map(recorded_gray_profile);
    // RGB model colours stay encoded at every depth. Only reconstruct an encoded profile
    // for a linear tag. A 32-bit document can already carry the original curves (#34810).
    let from_record = from_record.map(|p| (*p).clone()).or_else(|| {
        let linear_rgb = dst_colours.is_some()
            && doc.mode == ColorMode::Rgb
            && doc.depth == SampleType::F32
            && src.trc.as_ref().is_some_and(|curves| curves.iter().all(curve_is_linear))
            && src.a2b.iter().chain(&src.b2a).all(Option::is_none);
        linear_rgb.then(|| crate::image_cmds::encoded_colour_profile(doc.icc_profile.as_deref().map(Vec::as_slice))).flatten()
    });
    let transform = match (from_record, dst_colours) {
        (None, None) => None,
        (from, to) => Some(Transform::new(from.as_ref().unwrap_or(src), to.unwrap_or(dst), intent, bpc).map_err(cms_err)?),
    };
    doc.gray_before_linear = None;
    Ok(transform)
}

fn convert_fill(f: &mut Fill, from: ColorMode, separation: Option<&Separation>, cc: &mut dyn FnMut(&mut Color)) {
    match f {
        Fill::Solid(c) => cc(c),
        Fill::Gradient { stops, opacity_stops, interpolation, .. } => {
            convert_gradient(stops, opacity_stops, interpolation.as_deref_mut(), from, separation, cc);
        }
        Fill::Pattern { .. } => {}
    }
}

/// Converts a gradient's rendered stops and Photoshop's own gradient kept with them (#13557).
/// While the rendered stops are still that gradient baked, they are baked again from the
/// converted gradient, so a save still writes it: converting the dense baked stops one by one
/// does not give exactly the converted gradient baked. Otherwise (no kept gradient, or stops
/// edited since) both are converted as they are.
///
/// `from` is the document's old mode, the only one `cc` converts. Kept stops in another model
/// (Lab stops of a method other than Classic, which bake into stops in `from`) are first brought
/// into `from` as baking reads them, so the rendered stops baked again are converted too. A gradient
/// that a CMYK document renders from RGB stops is brought into its inks by `separation`.
fn convert_gradient(
    stops: &mut Vec<(f32, Color)>,
    opacity: &[(f32, f32)],
    source: Option<&mut photocraft_doc::effects::GradientInterpolation>,
    from: ColorMode,
    separation: Option<&Separation>,
    cc: &mut dyn FnMut(&mut Color),
) {
    let Some(source) = source else {
        convert_plain_stops(stops, from, separation, cc);
        return;
    };
    let baked = photocraft_io::gradient_bake::interpolation_matches(source, stops, opacity);
    convert_gradient_source(source, baked, stops.iter().any(|s| s.1.mode == from), from, separation, cc);
    if baked {
        *stops = photocraft_io::gradient_bake::bake_interpolation(source);
    } else {
        stops.iter_mut().for_each(|s| cc(&mut s.1));
    }
}

/// Converts the stops of a gradient that keeps no other. Leaving a CMYK document they can be RGB (a fill
/// layer at Smoothness 0, #28532): `separation` brings those into its inks first, as the compositor does.
fn convert_plain_stops(stops: &mut [(f32, Color)], from: ColorMode, separation: Option<&Separation>, cc: &mut dyn FnMut(&mut Color)) {
    if let Some(Separation(space)) = separation {
        with_cmyk_space(space.as_ref(), || stops.iter_mut().filter(|s| s.1.mode != from).for_each(|s| s.1 = s.1.in_mode(from)));
    }
    stops.iter_mut().for_each(|s| cc(&mut s.1));
}

/// The retained-source conversion order shared by Mode and bounded native brush projection.
fn convert_gradient_source(
    source: &mut photocraft_doc::effects::GradientInterpolation,
    baked: bool,
    rendered_in_from: bool,
    from: ColorMode,
    separation: Option<&Separation>,
    cc: &mut dyn FnMut(&mut Color),
) {
    // Stops rendered in `from` were converted with the built-in profile, whatever the document's is.
    let space = if rendered_in_from { None } else { separation.and_then(|s| s.0.as_ref()) };
    if baked && (rendered_in_from || separation.is_some()) {
        with_cmyk_space(space, || source.stops.iter_mut().filter(|s| s.1.mode != from).for_each(|s| s.1 = s.1.in_mode(from)));
    }
    source.stops.iter_mut().for_each(|s| cc(&mut s.1));
}

/// Applies `cc` to every colour value of `l` (fill, text, shape and effect colours), recursing
/// into groups. `from` is the mode whose colours `cc` converts.
fn convert_layer_colors(l: &mut Layer, from: ColorMode, separation: Option<&Separation>, cc: &mut dyn FnMut(&mut Color)) {
    let mut touched_fx = false;
    for e in &mut l.effects.items {
        touched_fx = true;
        match e {
            Effect::DropShadow(s) | Effect::InnerShadow(s) => cc(&mut s.color),
            Effect::OuterGlow(g) | Effect::InnerGlow(g) => paint_colors(&mut g.paint, cc),
            Effect::Stroke(s) => match &mut s.paint {
                // A recorded Method keeps the gradient's editable stops too (#16766), as an overlay's.
                FxPaint::Gradient(g) => convert_gradient(&mut g.stops, &g.opacity_stops, s.fill.interpolation.as_mut(), from, separation, cc),
                paint => paint_colors(paint, cc),
            },
            Effect::ColorOverlay { color, .. } => cc(color),
            Effect::GradientOverlay { gradient, interpolation, .. } => {
                convert_gradient(&mut gradient.stops, &gradient.opacity_stops, interpolation.as_mut(), from, separation, cc);
            }
            Effect::Satin(s) => cc(&mut s.color),
            Effect::BevelEmboss(b) => {
                cc(&mut b.highlight_color);
                cc(&mut b.shadow_color);
            }
            Effect::PatternOverlay { .. } => {}
        }
    }
    let _ = touched_fx;
    match &mut l.content {
        LayerContent::Fill(f) => convert_fill(f, from, separation, cc),
        LayerContent::Text(tx) => {
            for c in std::iter::once(&mut tx.color).chain(tx.runs.iter_mut().map(|r| &mut r.style.color)) {
                drawn_type_color(c, from);
                cc(c);
            }
        }
        LayerContent::Shape(sh) => {
            if let Some(f) = &mut sh.fill {
                convert_fill(f, from, separation, cc);
            }
            if let Some(s) = &mut sh.stroke {
                convert_fill(&mut s.paint, from, separation, cc);
            }
        }
        LayerContent::Group(g) => {
            for c in &mut g.children {
                convert_layer_colors(c, from, separation, cc);
            }
        }
        _ => {}
    }
}

/// Applies `cc` to every colour a type style sets (character styles, paragraph styles and Basic
/// Paragraph), so type converted with its document still matches its styles instead of showing
/// a local override. `from` as for [`convert_layer_colors`].
fn convert_style_colors(st: &mut TextStyles, from: ColorMode, cc: &mut dyn FnMut(&mut Color)) {
    let sets = st
        .character
        .iter_mut()
        .map(|c| &mut c.attrs)
        .chain(st.paragraph.iter_mut().chain([&mut st.basic]).flat_map(|p| [&mut p.para_attrs, &mut p.char_attrs]));
    for attrs in sets {
        for v in attrs.values_mut().filter(|v| v.is_object()) {
            let Ok(mut c) = serde_json::from_value::<Color>(v.clone()) else { continue };
            drawn_type_color(&mut c, from);
            cc(&mut c);
            if let Ok(n) = serde_json::to_value(c) {
                *v = n;
            }
        }
    }
}

fn paint_colors(p: &mut FxPaint, cc: &mut dyn FnMut(&mut Color)) {
    match p {
        FxPaint::Color(c) => cc(c),
        FxPaint::Gradient(g) => g.stops.iter_mut().for_each(|s| cc(&mut s.1)),
        FxPaint::Pattern { .. } => {}
    }
}

/// Converts every pixel layer (and cached text/shape/smart pixels and fill caches) of `doc`
/// from its profile to `dst`, switching the mode to `dst`'s colour space. Masks, alpha
/// channels and the selection are untouched; fill, text, shape and effect colours are
/// converted. A Duotone document going to a colour space starts from its ink colours
/// ([`ink_duotone`]). The document is tagged with `dst`.
pub fn convert_document(doc: &mut Document, dst: &Profile, intent: Intent, bpc: bool) -> Result<()> {
    let untagged = working_profile(doc.mode);
    convert_document_from(doc, &untagged, dst, intent, bpc)
}

/// [`convert_document`] with the profile an untagged document is taken in given explicitly: for a
/// session that is Color Settings' working space, which the free function cannot know (#14224).
/// Only that fallback changes: a document with a usable embedded profile converts from it, read
/// after [`ink_duotone`] has turned a Duotone one into sRGB, exactly as [`convert_document`] does.
pub fn convert_document_from(doc: &mut Document, untagged: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<()> {
    convert_document_landing(doc, untagged, dst, None, intent, bpc)
}

/// [`convert_document_from`] for layers landing in another document: `dst_colours`, given when `dst`
/// is the linear tag of a widened Grayscale document, is the gray that document's fill, text, shape
/// and effect colours are in, which the copies' colours convert to instead of the tag (#29778).
pub(crate) fn convert_document_landing(
    doc: &mut Document,
    untagged: &Profile,
    dst: &Profile,
    dst_colours: Option<&Profile>,
    intent: Intent,
    bpc: bool,
) -> Result<()> {
    let to_mode = space_mode(dst.color_space).ok_or_else(|| EngineError::Other(format!("cannot convert to a {:?} profile", dst.color_space)))?;
    if to_mode != ColorMode::Grayscale {
        ink_duotone(doc);
    }
    let embedded = embedded_profile(doc);
    let src: &Profile = embedded.as_deref().unwrap_or(untagged);
    let from_mode = doc.pixel_format().mode;
    let t = Transform::new(src, dst, intent, bpc).map_err(cms_err)?;
    let widened = widened_gray_colour_transform(doc, src, dst, dst_colours, intent, bpc)?;
    let fmt = PixelFormat::new(to_mode, doc.depth, true);
    crate::image_cmds::for_each_surface(&mut doc.layers, false, &mut |surf, _| {
        let f = PixelFormat { alpha: surf.format().alpha, ..fmt };
        *surf = convert_surface(surf, from_mode, f, &t);
    });
    convert_model_colors(doc, from_mode, to_mode, widened.as_ref().unwrap_or(&t));
    doc.mode = to_mode;
    doc.icc_profile = Some(dst.to_bytes());
    // Leaving Indexed / Duotone: the palette and inks no longer apply.
    doc.color_table = None;
    doc.duotone = None;
    crate::adjust_params::fit_light_layers(doc);
    Ok(())
}

/// Turns a Duotone document into sRGB by mapping every layer's gray pixels and colour values to
/// their printed ink colour ([`PreparedDuotone::render`], sRGB like the inks), so converting to a
/// colour mode or with Image › Mode › Grayscale preserves the inks' look on opaque layers.
/// Because inks are applied per layer rather than to the composite, semi-transparent or blended
/// layers can shift relative to the canvas preview unless flattened first.
/// Other documents (and Duotone without inks) are left alone.
fn ink_duotone(doc: &mut Document) {
    if doc.mode != ColorMode::Duotone {
        return;
    }
    let Some(d) = doc.duotone.take_if(|d| !d.inks.is_empty()) else { return };
    let prepared = d.prepare();
    crate::image_cmds::for_each_surface(&mut doc.layers, false, &mut |surf, _| *surf = ink_surface_prepared(surf, &prepared));
    for l in &mut doc.layers {
        convert_layer_colors(l, ColorMode::Duotone, None, &mut |c| {
            if matches!(c.mode, ColorMode::Grayscale | ColorMode::Duotone) {
                let [r, g, b] = prepared.render(c.c[0]);
                *c = Color::rgba(r, g, b, c.alpha);
            }
        });
    }
    convert_style_colors(&mut doc.text_styles, ColorMode::Duotone, &mut |c| {
        if matches!(c.mode, ColorMode::Grayscale | ColorMode::Duotone) {
            let [r, g, b] = prepared.render(c.c[0]);
            *c = Color::rgba(r, g, b, c.alpha);
        }
    });
    doc.mode = ColorMode::Rgb;
    doc.icc_profile = Some(Builtin::Srgb.profile().to_bytes());
}

#[cfg(test)]
fn ink_surface(s: &Surface, d: &photocraft_doc::Duotone) -> Surface {
    ink_surface_prepared(s, &d.prepare())
}

/// The RGB surface of a gray surface's ink colours (same depth and alpha), one parallel pass
/// over the tiles. Non-gray surfaces are returned unchanged.
fn ink_surface_prepared(s: &Surface, d: &PreparedDuotone) -> Surface {
    use rayon::prelude::*;
    let sf = s.format();
    if sf.mode != ColorMode::Grayscale {
        return s.clone();
    }
    let to = PixelFormat { mode: ColorMode::Rgb, ..sf };
    let (ss, ds) = (sf.channels(), to.channels());
    let ink = |src: &[f32], out: &mut [f32]| {
        let [r, g, b] = d.render(src.first().copied().unwrap_or(0.0));
        for (o, v) in out.iter_mut().zip([r, g, b].into_iter().chain(src.get(1).copied())) {
            *o = v;
        }
    };
    let mut dp = vec![0.0f32; ds];
    ink(&s.default_pixel(), &mut dp);
    let mut out = Surface::with_default(to, &dp);
    // Each distinct tile is inked once; coordinates that share a tile (a filled background)
    // share the inked one.
    let mut distinct: Vec<std::sync::Arc<photocraft_raster::Tile>> = Vec::new();
    let mut slot: std::collections::HashMap<*const photocraft_raster::Tile, usize> = std::collections::HashMap::new();
    let tiles: Vec<(photocraft_geom::TileCoord, usize)> = s
        .tiles()
        .map(|(c, tile)| {
            let i = *slot.entry(std::sync::Arc::as_ptr(tile)).or_insert_with(|| {
                distinct.push(tile.clone());
                distinct.len() - 1
            });
            (*c, i)
        })
        .collect();
    let inked: Vec<Vec<u8>> = distinct
        .par_iter()
        .map(|t| {
            let src = t.bytes();
            let n = src.len() / sf.bytes_per_pixel().max(1);
            let mut dst = vec![0u8; n * to.bytes_per_pixel()];
            let (mut px, mut o) = ([0.0f32; 2], [0.0f32; 4]);
            for i in 0..n {
                for (k, v) in px.iter_mut().enumerate().take(ss) {
                    *v = photocraft_color::read_sample(&src, sf.sample, i * ss + k);
                }
                ink(&px[..ss], &mut o[..ds]);
                for (k, v) in o.iter().enumerate().take(ds) {
                    photocraft_color::write_sample(&mut dst, to.sample, i * ds + k, *v);
                }
            }
            dst
        })
        .collect();
    let shared: Vec<Option<std::sync::Arc<photocraft_raster::Tile>>> = inked
        .iter()
        .map(|bytes| {
            let coord = photocraft_geom::TileCoord::new(0, 0);
            let mut surface = Surface::new(to);
            let mut tile = surface.tile_mut(coord).bytes_mut();
            if tile.len() != bytes.len() {
                return None;
            }
            tile.copy_from_slice(bytes);
            drop(tile);
            surface.tile(coord).cloned()
        })
        .collect();
    for (coord, index) in tiles {
        if let Some(Some(tile)) = shared.get(index) {
            out.put_tiles([(coord, tile.clone())]);
        }
    }
    out
}

/// The transparent Index layer's locks belong only to Indexed mode: leaving it frees them, also from a layer that
/// no longer has the Background traits. The mode takes no lock of the user's, so these are the conversion's own.
fn clear_indexed_only_locks(doc: &mut Document, mode: ColorMode) {
    let bounds = doc.bounds();
    if doc.mode == ColorMode::Indexed
        && mode != ColorMode::Indexed
        && doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some())
        && let Some(layer) = doc.layers.first_mut()
        && (layer.locks.artboard || crate::extra_cmds::layer_has_clear_pixels(layer, bounds))
    {
        layer.locks.transparency = false;
        layer.locks.position = false;
        layer.locks.artboard = false;
    }
}

/// Image › Mode › RGB/Grayscale/CMYK/Lab through the CMS. Params: `profile` (destination,
/// default the mode's working profile; Indexed→RGB without an explicit profile instead expands
/// the already-RGB storage without changing its encoded samples or ICC bytes), `intent`
/// (default relative), `bpc` (default true).
pub fn convert_mode(s: &mut Session, mode: ColorMode, p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    // Grayscale, CMYK and Lab flatten first when asked, as the menu's Flatten answer does (#23482, #28453).
    // The choice is validated before any route, so a malformed value is refused from a
    // Multichannel source too.
    let flatten_command = match mode {
        ColorMode::Grayscale => Some("image.mode.grayscale"),
        ColorMode::Cmyk => Some("image.mode.cmyk"),
        ColorMode::Lab => Some("image.mode.lab"),
        _ => None,
    };
    let flatten = match flatten_command {
        Some(command) if crate::image_cmds::mode_change_flatten(p, command)? => Some(command),
        _ => None,
    };
    if doc.mode == ColorMode::Multichannel && mode != ColorMode::Multichannel {
        return crate::multichannel_cmds::convert_from(s, mode, flatten);
    }
    if doc.mode == mode && p.get("profile").is_none() {
        // A document already in the mode still flattens when the step asks for it; without
        // Flatten the same-mode step stays a no-op (#23494).
        if let Some(command) = flatten {
            s.edit(mode_step_label(mode), |doc, active| flatten_for_conversion(doc, active, command))?;
        }
        return Ok(Value::Null);
    }
    crate::channel_cmds::admit_mode(doc, mode)?;
    let spec = p.get("profile").and_then(Value::as_str);
    let preserve_indexed_rgb = spec.is_none()
        && doc.mode == ColorMode::Indexed
        && mode == ColorMode::Rgb
        && doc.icc_profile.as_ref().is_none_or(|bytes| profile_from_bytes(bytes).ok().is_some_and(|p| p.color_space == ColorSpace::Rgb));
    // An automation gate means the caller only holds directory capabilities: a desktop working
    // space stored as an .icc path is outside them (a fresh headless session's never is).
    // Indexed → RGB without a profile keeps the document's own profile and reads no working space.
    if s.authorize.is_some() && !preserve_indexed_rgb && s.color().working_reads_file(spec, mode) {
        let example = match mode_space(mode) {
            ColorSpace::Cmyk => Builtin::CoatedCmyk,
            ColorSpace::Gray => Builtin::DotGain20Compat,
            ColorSpace::Lab => Builtin::LabD50,
            _ => Builtin::Srgb,
        };
        return Err(EngineError::Other(format!(
            "the working {mode:?} space in Color Settings is a profile file, which automation can't read; pass a built-in `profile` (for example `{}`)",
            example.id()
        )));
    }
    // The conversion also starts from the document's profile, which for an untagged RGB or
    // Grayscale document is Color Settings' working space (`untagged_profile` below).
    let untagged_indexed_rgb = preserve_indexed_rgb && embedded_profile(doc).is_none() && s.color().working_reads_file(None, ColorMode::Rgb);
    if s.authorize.is_some() && (s.color().untagged_reads_file(doc) || untagged_indexed_rgb) {
        return Err(EngineError::Other(format!(
            "the document has no profile, so it is taken in the working {:?} space in Color Settings, which is a profile file that automation can't read; assign a built-in profile first (`edit.assignProfile`)",
            if untagged_indexed_rgb { ColorMode::Rgb } else { doc.mode }
        )));
    }
    // The conversion is written into the document: a slow working space file is waited for.
    if !(preserve_indexed_rgb && embedded_profile(doc).is_some()) {
        s.color().await_working(spec, mode);
    }
    s.color().await_untagged(doc);
    let dst = match spec {
        Some(spec) => s.color().resolve(spec, Some(doc), Some(mode))?,
        // Indexed → RGB keeps its samples and its ICC bytes, so the space of the document that
        // results is its embedded profile, or the working space of Color Settings when it carries
        // none - the same space the canvas shows it in (#14224).
        None if preserve_indexed_rgb => embedded_profile(doc).unwrap_or_else(|| s.color().working(ColorMode::Rgb)),
        None => s.color().working(mode),
    };
    if space_mode(dst.color_space)
        != Some(match mode {
            ColorMode::Bitmap | ColorMode::Duotone => ColorMode::Grayscale,
            ColorMode::Indexed | ColorMode::Multichannel => ColorMode::Rgb,
            m => m,
        })
    {
        return Err(EngineError::Other(format!("profile `{}` is {:?}, not {mode:?}", dst.description, dst.color_space)));
    }
    let intent = intent_or(p, s.color().settings.intent())?;
    let bpc = bool_param(p, "bpc", s.color().settings.bpc);
    // An untagged document starts in Color Settings' working space, the space the canvas shows it
    // in, not in the mode's built-in default (#14224). A tagged one converts from its embedded
    // profile, so no working space is read for it.
    let untagged = s.color().document_profile(doc);
    // One active channel is kept as the grey picture (#29064).
    if mode == ColorMode::Grayscale
        && let Some(source) = s.active().and_then(extract_channel::source)
    {
        crate::image_cmds::mode_change_flatten(p, "image.mode.grayscale")?;
        return extract_channel::run(s, source, &untagged, &dst, intent, bpc);
    }
    let ratio = if doc.mode == ColorMode::Bitmap && mode == ColorMode::Grayscale { bitmap_to_gray_ratio(p)? } else { 1 };
    let (ow, oh) = (doc.size.width, doc.size.height);
    // A ratio that does not divide both sides would cut pixels off: the size is kept then (#30435).
    let shrink_bitmap = ratio > 1 && ow.is_multiple_of(ratio) && oh.is_multiple_of(ratio);
    let (nw, nh) = if shrink_bitmap { (ow / ratio, oh / ratio) } else { (ow, oh) };
    let label = mode_step_label(mode);
    let reply = json!({ "profile": dst.description, "intent": intent.id(), "bpc": bpc });
    if preserve_indexed_rgb {
        s.edit(label, |doc, _| {
            clear_indexed_only_locks(doc, mode);
            doc.mode = ColorMode::Rgb;
            doc.color_table = None;
            doc.duotone = None;
            Ok(())
        })?;
        Ok(reply)
    } else {
        let dither = mode == ColorMode::Grayscale && doc.mode == ColorMode::Rgb && doc.depth == SampleType::U8 && s.color().settings.dither;
        if shrink_bitmap {
            s.set_sampler_map(photocraft_geom::Affine { m: [f64::from(nw) / f64::from(ow.max(1)), 0.0, 0.0, f64::from(nh) / f64::from(oh.max(1)), 0.0, 0.0] });
            // The before image takes the resize too. Bilinear is the plain block average at these whole-number reductions.
            s.set_canvas_step(crate::before_image_cmds::CanvasStep::Resize {
                cmd: "image.mode.grayscale",
                resolution: None,
                resample: Some((photocraft_doc::Size::new(nw, nh), photocraft_algo::resample::Resample::Bilinear)),
                scale_styles: false,
                noise: None,
            });
        }
        let edit = move |doc: &mut Document, active: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
            clear_indexed_only_locks(doc, mode);
            if let Some(command) = flatten {
                flatten_for_conversion(doc, active, command)?;
            } else if let Some(target) = crate::image_cmds::DiscardingMode::of(mode).filter(|target| target.discards_from(doc)) {
                crate::image_cmds::discard_mode_adjustments(doc, active, target, true);
            }
            // Image › Mode › Grayscale grays the printed colours, not the gray under the inks (#29017).
            // Done here because Convert to Profile and opening a file keep that gray.
            if mode == ColorMode::Grayscale {
                ink_duotone(doc);
            }
            let lost = crate::adjust_params::light_loss(doc, mode);
            if dither {
                profile_dither::grayscale(doc, &untagged, &dst, intent, bpc)?;
            } else {
                convert_document_from(doc, &untagged, &dst, intent, bpc)?;
            }
            if shrink_bitmap {
                downsample_bitmap_blocks(doc, ratio, ow, oh, nw, nh);
            }
            Ok(lost)
        };
        crate::jobs::edit_job(s, label, edit, |lost| crate::adjust_params::with_warnings(reply, lost))
    }
}

fn bitmap_to_gray_ratio(p: &Value) -> Result<u32> {
    match p.get("ratio") {
        None | Some(Value::Null) => Ok(1),
        Some(v) => size_ratio(v)
            .ok_or_else(|| EngineError::BadParams { cmd: "image.mode.grayscale".into(), msg: "`ratio` must be a whole number from 1 to 16".into() }),
    }
}

/// A Size Ratio `image.mode.grayscale` takes: a whole number from 1 to 16, which a dialog's number field gives as `4.0`.
pub(crate) fn size_ratio(v: &Value) -> Option<u32> {
    v.as_f64().filter(|n| n.fract() == 0.0 && (1.0..=16.0).contains(n)).map(|n| n as u32)
}

/// Averages each `ratio x ratio` pixel block into one Grayscale pixel while keeping `doc.resolution_dpi` unchanged (#30435).
/// `ratio` divides `ow` and `oh`.
fn downsample_bitmap_blocks(doc: &mut Document, ratio: u32, ow: u32, oh: u32, nw: u32, nh: u32) {
    crate::image_cmds::for_each_surface(&mut doc.layers, true, &mut |surf, _| {
        *surf = block_average_surface(surf, ratio);
    });
    for ch in doc.channels.iter_mut().chain(doc.quick_mask.as_mut()) {
        ch.surface = block_average_surface(&ch.surface, ratio);
    }
    if let Some(sel) = &doc.selection {
        doc.selection = Some(block_average_surface(sel, ratio));
    }
    // Feathers are drawn in document pixels, so they shrink with the pixels; stored PSD layer rects
    // are in the old coordinates.
    crate::image_cmds::for_each_layer(&mut doc.layers, &mut |l| crate::image_cmds::scale_feathers(l, 1.0 / ratio as f32));
    crate::image_cmds::clear_psd_rects(&mut doc.layers);
    let (sx, sy) = (f64::from(nw) / f64::from(ow.max(1)), f64::from(nh) / f64::from(oh.max(1)));
    crate::canvas_geom::transform_geometry(doc, &photocraft_geom::Affine { m: [sx, 0.0, 0.0, sy, 0.0, 0.0] });
    doc.size = photocraft_doc::Size::new(nw, nh);
    crate::canvas_geom::refresh_before_mockups(doc);
}

fn block_average_surface(surf: &Surface, ratio: u32) -> Surface {
    let fmt = surf.format();
    // Pixels with no stored tile read as the default pixel (a Reveal All mask is all default).
    let default = surf.default_pixel();
    let mut out = Surface::with_default(fmt, &default);
    let ch = fmt.channels();
    let r = ratio as i32;
    let count = (ratio * ratio) as f32;
    // The stored tiles tell which blocks to average, wherever they lie: samples beyond the canvas
    // (remnants of a moved selection, say) scale with the document like the ones inside. The blocks
    // start at the origin, so a block never straddles the canvas edge (`ratio` divides its sides),
    // and each is read whole, default pixels included. A block on a tile edge is met by both tiles
    // and written twice with the same value.
    for (tc, _) in surf.tiles() {
        let t = tc.rect();
        let (dx0, dx1) = (t.x0.div_euclid(r), (t.x1 - 1).div_euclid(r) + 1);
        let (dy0, dy1) = (t.y0.div_euclid(r), (t.y1 - 1).div_euclid(r) + 1);
        let dw = (dx1 - dx0) as usize;
        // Widened: the first block of a tile at the coordinate limit starts below `i32::MIN`.
        let sx0 = i64::from(dx0) * i64::from(r);
        let sw = dw * ratio as usize;
        let mut dst_row = vec![0.0f32; dw * ch];
        for dy in dy0..dy1 {
            let strip = read_block_strip(surf, &default, sx0, i64::from(dy) * i64::from(r), sw, ratio as usize);
            for (i, dst) in dst_row.chunks_exact_mut(ch).enumerate() {
                dst.fill(0.0);
                for ry in 0..ratio as usize {
                    for rx in i * ratio as usize..(i + 1) * ratio as usize {
                        let src = &strip[(ry * sw + rx) * ch..];
                        for c in 0..ch {
                            dst[c] += src[c];
                        }
                    }
                }
                for v in dst.iter_mut() {
                    *v /= count;
                }
            }
            out.write_region(photocraft_geom::Rect::from_xywh(dx0, dy, dw as u32, 1), &dst_row);
        }
    }
    out
}

/// The `w x h` samples of `surf` at (`x`, `y`), which may lie partly beyond the `i32` coordinates a
/// surface can address: what it cannot hold reads as the default pixel `default`.
fn read_block_strip(surf: &Surface, default: &[f32], x: i64, y: i64, w: usize, h: usize) -> Vec<f32> {
    use photocraft_geom::Rect;
    let (min, max) = (i64::from(i32::MIN), i64::from(i32::MAX));
    if x >= min && x + w as i64 <= max && y >= min && y + h as i64 <= max {
        return surf.read_region(Rect::from_xywh(x as i32, y as i32, w as u32, h as u32));
    }
    let ch = default.len();
    let mut out: Vec<f32> = default.iter().copied().cycle().take(w * h * ch).collect();
    let (xa, xb) = (x.max(min), (x + w as i64).min(max));
    if xa >= xb {
        return out;
    }
    for ry in 0..h {
        let row = y + ry as i64;
        if row < min || row >= max {
            continue;
        }
        let samples = surf.read_region(Rect::new(xa as i32, row as i32, xb as i32, row as i32 + 1));
        let at = ((ry * w) as i64 + (xa - x)) as usize * ch;
        out[at..at + samples.len()].copy_from_slice(&samples);
    }
    out
}

/// History name of a conversion to `mode`: its Image › Mode menu item, as the reference
/// application names the step (#15176).
pub(crate) fn mode_step_label(mode: ColorMode) -> &'static str {
    match mode {
        ColorMode::Bitmap => "Bitmap",
        ColorMode::Grayscale => "Grayscale",
        ColorMode::Duotone => "Duotone",
        ColorMode::Indexed => "Indexed Color",
        ColorMode::Rgb => "RGB Color",
        ColorMode::Cmyk => "CMYK Color",
        ColorMode::Lab => "Lab Color",
        ColorMode::Multichannel => "Multichannel",
    }
}

// ------------------------------------------------------------------ gamut

/// Out-of-gamut mask of the document composite: one byte per canvas pixel (255 = out of gamut,
/// transparent pixels never are), plus the count. The check uses
/// [`DichromatGamut`](crate::proof_sim::DichromatGamut) for Protanopia proofs and `setup`'s
/// profile for other setups (including Deuteranopia until measured).
/// The source is the mode's [`composite_profile`]. A session uses [`ColorState::composite_profile`],
/// the space the canvas shows ([`ColorState::gamut_mask`], #14224).
pub fn gamut_mask(doc: &Document, setup: &ProofSetup, threshold: f32) -> Result<(Vec<u8>, usize)> {
    if proofs_own_inks(doc, &document_profile(doc), setup) {
        return Ok(in_gamut(doc));
    }
    gamut_mask_against(doc, &composite_profile(doc), setup, threshold)
}

/// Whether `setup` proofs a CMYK document in the document's own profile: every ink it holds is one the proof prints, so
/// the gamut warning flags nothing, whatever the RGB composite on the display looks like (#30836).
/// Always false for [`ProofKind::Protanopia`](crate::proof_sim::ProofKind::Protanopia), which is
/// judged by [`DichromatGamut`](crate::proof_sim::DichromatGamut) rather than `setup.profile`.
fn proofs_own_inks(doc: &Document, own: &Profile, setup: &ProofSetup) -> bool {
    setup.kind != crate::proof_sim::ProofKind::Protanopia && doc.mode == ColorMode::Cmyk && crate::file_cmds::same_profile(own, &setup.profile)
}

/// [`gamut_mask`] for a document with no pixel out of gamut. Empty past [`photocraft_compose::MAX_RENDER_PIXELS`], where
/// the composite a mask is made from is empty too.
fn in_gamut(doc: &Document) -> (Vec<u8>, usize) {
    let pixels = u64::from(doc.size.width) * u64::from(doc.size.height);
    let len = if pixels > photocraft_compose::MAX_RENDER_PIXELS { 0 } else { usize::try_from(pixels).unwrap_or(0) };
    (vec![0; len], 0)
}

fn gamut_mask_against(doc: &Document, source: &Profile, setup: &ProofSetup, threshold: f32) -> Result<(Vec<u8>, usize)> {
    if let Some(check) = crate::proof_sim::DichromatGamut::for_kind(source, setup.kind, threshold)? {
        let buf = photocraft_compose::flatten(doc);
        let mut mask = vec![0u8; buf.px.len()];
        let count = check.mask_rgba(&buf.px, &mut mask);
        return Ok((mask, count));
    }
    let check = GamutCheck::new(source, &setup.profile, threshold).map_err(cms_err)?;
    let buf = photocraft_compose::flatten(doc);
    let mut mask = vec![0u8; buf.px.len()];
    let count = check.mask_rgba(&buf.px, &mut mask).map_err(cms_err)?;
    Ok((mask, count))
}

// ------------------------------------------------------------------ commands

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// Edit > Convert to Profile: a document open, and not in Bitmap mode, where the reference
/// application greys it (#14263).
fn convert_profile_enabled(s: &Session) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or("no document open")?.doc;
    if doc.mode == ColorMode::Bitmap {
        return Err("Convert to Profile is not available for Bitmap documents".into());
    }
    Ok(())
}

/// Assign Profile is greyed for Lab, Bitmap and Multichannel documents, as in the reference
/// application, and a script that runs it there fails (#14238). Convert to Profile is greyed
/// for Bitmap only ([`convert_profile_enabled`]): it stays enabled for Lab and Multichannel.
fn assign_profile_enabled(s: &Session) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or_else(|| "no document open".to_string())?.doc;
    let mode = match doc.mode {
        ColorMode::Lab => "Lab",
        ColorMode::Bitmap => "Bitmap",
        ColorMode::Multichannel => "Multichannel",
        _ => return Ok(()),
    };
    Err(format!("not available in {mode} mode"))
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn assign_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let spec =
        p.get("profile").and_then(Value::as_str).ok_or_else(|| EngineError::BadParams { cmd: "edit.assignProfile".into(), msg: "missing `profile`".into() })?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let bytes = if spec == "none" {
        None
    } else if spec == "embedded" {
        // Keeps the document's own tag byte for byte, readable or not (corrupt bytes, or a profile of another colour
        // space). `document` instead resolves the tag and falls back to the working profile when it cannot be read.
        match &doc.icc_profile {
            Some(tag) => Some(tag.clone()),
            None => return Err(EngineError::Other("the document has no embedded profile to keep".into())),
        }
    } else {
        // A working-space alias waits for a slow profile file, so the stand-in is never written as the tag.
        s.color().await_working(Some(spec), doc.mode);
        let prof = s.color().resolve(spec, Some(doc), None)?;
        if prof.color_space != mode_space(doc.mode) {
            return Err(EngineError::Other(format!("profile `{}` is {:?}; the document is {:?}", prof.description, prof.color_space, doc.mode)));
        }
        // A 32-bit document is tagged with the linear variant of the profile (#14239).
        let written = if doc.depth == SampleType::F32 { linear_variant(&prof)? } else { prof.to_bytes() };
        // A profile with the tag's description and colours is the tag: its own bytes are kept, so assigning it again does
        // not replace the tag's other header data (another creation date, say). The command still names the chosen profile,
        // so a recorded step stays the same on any document.
        let wanted = if doc.depth == SampleType::F32 { profile_from_bytes(&written).ok() } else { Some(prof) };
        match (embedded_profile(doc), wanted) {
            (Some(tag), Some(wanted)) if tag.description == wanted.description && tag.same_colors(&wanted) => doc.icc_profile.clone(),
            _ => Some(written),
        }
    };
    let desc = match &bytes {
        Some(b) => profile_from_bytes(b).map(|p| p.description.clone()).unwrap_or_default(),
        None => "none".into(),
    };
    s.edit("Assign Profile", |doc, _| {
        doc.icc_profile = bytes;
        Ok(())
    })?;
    Ok(json!({ "profile": desc }))
}

/// Whether a tone curve is linear: the identity, or any gamma, parametric or table form that evaluates as one
/// (`Curve::is_identity` is false for every parametric curve above type 0, even `[1, 1, 0, 1, 0, 0, 0]`).
fn curve_is_linear(c: &craft_cms::Curve) -> bool {
    use craft_cms::Curve;
    const EPS: f64 = 1e-9;
    match c {
        // Gamma 1, a type 0 curve with g = 1 and a table whose every entry is on the diagonal.
        Curve::Identity | Curve::Gamma(_) | Curve::Table(_) => c.is_identity(),
        Curve::Parametric { kind: 0, .. } => c.is_identity(),
        // Types 1-4 are two branches split at `d` (types 1 and 2 at -b/a): the upper `(a x + b)^g + e`, the lower
        // constant (1, 2) or `c x + f` (3, 4). Each branch that covers part of [0, 1] must itself be the identity; the
        // branches are checked from their parameters, not by probing the curve, so a short piece can't hide.
        Curve::Parametric { kind, p } => {
            let [g, a, b, cc, d, e, f] = *p;
            let (split, upper_offset) = match kind {
                1 => (if a != 0.0 { -b / a } else { f64::INFINITY }, 0.0),
                2 => (if a != 0.0 { -b / a } else { f64::INFINITY }, cc),
                3 => (d, 0.0),
                _ => (d, e),
            };
            let lower_len = split.clamp(0.0, 1.0);
            // The evaluator clamps a power base at or below zero, so `a x + b` must stay nonnegative over the branch
            // for the offsets to cancel: at its lower end, `a x + b` with `a = 1`.
            let upper_start = split.clamp(0.0, 1.0);
            // The evaluator takes the upper branch from the split on, inclusive, so a split at 1 still evaluates x = 1 on it.
            let upper_ok = split > 1.0 || ((g - 1.0).abs() < EPS && (a - 1.0).abs() < EPS && (b + upper_offset).abs() < EPS && upper_start + b >= -EPS);
            let lower_ok = lower_len <= 0.0 || (matches!(kind, 3 | 4) && (cc - 1.0).abs() < EPS && (if *kind == 4 { f } else { 0.0 }).abs() < EPS);
            upper_ok && lower_ok
        }
    }
}

/// Whether `emb` is the linear variant of the working profile `working` (what a 32-bit document is tagged with after
/// Assign Profile, #14239): such a document is kept as it is when reopened, not offered a conversion to the working space.
fn is_linear_variant_of(emb: &Profile, working: &Profile) -> bool {
    linear_variant(working).ok().and_then(|b| profile_from_bytes(&b).ok()).is_some_and(|v| emb.same_colors(&v))
}

/// The profile a 32-bit document is tagged with when `prof` is assigned (#14239): 32-bit samples are linear, so an
/// RGB or Gray matrix/TRC profile becomes its linear variant (same primaries and white point, tone curves of gamma
/// 1.0), named "<description> (Linear RGB Profile)" or "(Linear Grayscale Profile)". A profile that is already linear,
/// or of another colour space, is kept as it is; an RGB or Gray profile with only lookup tables (no tone curves)
/// can't be made linear and is refused.
fn linear_variant(prof: &Profile) -> Result<Arc<Vec<u8>>> {
    let suffix = match prof.color_space {
        ColorSpace::Rgb => "Linear RGB Profile",
        ColorSpace::Gray => "Linear Grayscale Profile",
        _ => return Ok(prof.to_bytes()),
    };
    // The shaper of the profile's own colour space: matrix and curves for RGB, the grey curve for Gray. A stray tag of
    // the other kind doesn't make a profile convertible (CodeRabbit on #16083).
    let shaper = match prof.color_space {
        ColorSpace::Rgb => prof.matrix.is_some() && prof.trc.is_some(),
        _ => prof.gray_trc.is_some(),
    };
    if !shaper {
        return Err(EngineError::Other(format!("profile `{}` is built from lookup tables and has no linear variant for a 32-bit document", prof.description)));
    }
    let curves: Vec<&craft_cms::Curve> = match prof.color_space {
        ColorSpace::Rgb => prof.trc.iter().flatten().collect(),
        _ => prof.gray_trc.iter().collect(),
    };
    // Already linear: kept as it is, unless lookup tables are present, which the conversion uses before the curves
    // and which are removed below.
    let has_tables = prof.a2b.iter().chain(prof.b2a.iter()).any(Option::is_some);
    if !has_tables && curves.into_iter().all(curve_is_linear) {
        return Ok(prof.to_bytes());
    }
    let mut linear = prof.clone();
    if let Some(trc) = linear.trc.as_mut() {
        *trc = std::array::from_fn(|_| craft_cms::Curve::Gamma(1.0));
    }
    if linear.gray_trc.is_some() {
        linear.gray_trc = Some(craft_cms::Curve::Gamma(1.0));
    }
    // Tables made for the gamma-encoded curves would no longer match: the variant is matrix/TRC only.
    linear.a2b = [None, None, None];
    linear.b2a = [None, None, None];
    linear.description = format!("{} ({suffix})", prof.description);
    let linear = linear.with_encoded_bytes();
    // The tables are gone, so the matrix has to carry both directions: a profile whose tables made it usable but whose
    // matrix is singular must be refused before the tag changes (CodeRabbit on #16083).
    let intent = Intent::RelativeColorimetric;
    if linear.pcs_to_device(intent).is_err() || linear.device_to_pcs(intent).is_err() {
        return Err(EngineError::Other(format!("profile `{}` has no usable linear variant for a 32-bit document", prof.description)));
    }
    Ok(linear.to_bytes())
}

/// Read opt-in destructive profile options without accepting malformed values as defaults.
fn profile_option(p: &Value, key: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(value) => Err(EngineError::BadParams { cmd: "edit.convertToProfile".into(), msg: format!("`{key}` must be true or false, not {value}") }),
    }
}

/// Prepare displayed Smart pixels, refreshing only absent caches before a destructive edit.
pub(crate) fn prepare_profile_smart_layers(doc: &mut Document, rasterize: bool) -> Result<()> {
    let ids = {
        let mut pending = crate::allocation::capacity(doc.layers.len(), "preparing placed layers for profile conversion")?;
        pending.extend(doc.layers.iter().rev().map(|layer| (layer, true)));
        let mut ids = Vec::new();
        while let Some((layer, parent_visible)) = pending.pop() {
            let visible = parent_visible && layer.visible;
            if (rasterize || visible) && matches!(layer.content, LayerContent::Smart(_)) {
                ids.try_reserve(1).map_err(|_| EngineError::Other("not enough memory to prepare placed layers for profile conversion".into()))?;
                ids.push(layer.id);
            }
            if let Some(children) = layer.children() {
                pending
                    .try_reserve(children.len())
                    .map_err(|_| EngineError::Other("not enough memory to prepare placed layers for profile conversion".into()))?;
                pending.extend(children.iter().rev().map(|child| (child, visible)));
            }
        }
        ids
    };
    let format = doc.pixel_format();
    for id in ids {
        let mut layer = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
        if matches!(&layer.content, LayerContent::Smart(smart) if smart.cache.is_none()) {
            crate::smart_cmds::refresh_layer(doc, &mut layer)?;
        }
        let LayerContent::Smart(smart) = &layer.content else { return Err(EngineError::NoLayer(id)) };
        let surface =
            smart.cache.clone().ok_or_else(|| EngineError::Other(format!("could not render placed layer `{}` for profile conversion", layer.name)))?;
        let target = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        if rasterize {
            target.content = LayerContent::Raster(if surface.format() == format { surface } else { surface.convert(format) });
            target.psd_blocks.retain(|(key, _)| key != b"SoLd" && key != b"SoLE" && key != b"PlLd");
        } else {
            target.content = layer.content;
        }
    }
    Ok(())
}

/// Flatten in the source space so conversion preserves the composited appearance.
pub(crate) fn flatten_for_conversion(doc: &mut Document, active: &mut Option<photocraft_doc::LayerId>, cmd: &str) -> Result<()> {
    crate::file_cmds::check_flattenable(doc, cmd)?;
    prepare_profile_smart_layers(doc, false)?;
    let format = doc.pixel_format();
    let surface = photocraft_compose::flatten_to_surface(doc, format, Some([1.0, 1.0, 1.0]));
    let mut background = Layer::raster("Background", format);
    background.locks.transparency = true;
    background.locks.position = true;
    *crate::pixels_mut(&mut background)? = surface;
    *active = Some(background.id);
    // As Flatten Image does: layer-based slices of shown layers survive the merge as user slices.
    crate::cmd::slice_cmds::keep_layer_slices(doc);
    doc.layers = vec![background].into();
    Ok(())
}

/// Whether the measured RGB8-to-Gray conversion needs the UI's adjustment-layer question.
/// Resolve the actual destination, including working spaces and installed profiles.
pub fn convert_profile_needs_adjustment_warning(s: &Session, p: &Value) -> Result<bool> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if doc.mode != ColorMode::Rgb || doc.depth != SampleType::U8 || profile_option(p, "flatten")? {
        return Ok(false);
    }
    let spec = p
        .get("profile")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "edit.convertToProfile".into(), msg: "missing `profile`".into() })?;
    let dst = s.color().resolve(spec, Some(doc), None)?;
    Ok(dst.color_space == ColorSpace::Gray && !profile_discarded_adjustments(doc)?.is_empty())
}

/// Iterate groups without adding a recursive traversal of input documents.
fn profile_discarded_adjustments(doc: &Document) -> Result<Vec<photocraft_doc::LayerId>> {
    let mut pending = crate::allocation::capacity(doc.layers.len(), "finding profile adjustment layers")?;
    pending.extend(doc.layers.iter());
    let mut ids = Vec::new();
    while let Some(layer) = pending.pop() {
        if matches!(
            layer.content,
            LayerContent::Adjustment(
                photocraft_doc::Adjustment::HueSaturation { .. }
                    | photocraft_doc::Adjustment::ColorBalance { .. }
                    | photocraft_doc::Adjustment::Vibrance { .. }
                    | photocraft_doc::Adjustment::BlackWhite { .. }
            )
        ) {
            ids.try_reserve(1).map_err(|_| EngineError::Other("not enough memory to find profile adjustment layers".into()))?;
            ids.push(layer.id);
        }
        if let Some(children) = layer.children() {
            pending.try_reserve(children.len()).map_err(|_| EngineError::Other("not enough memory to find profile adjustment layers".into()))?;
            pending.extend(children);
        }
    }
    Ok(ids)
}

/// Refuses a conversion of `doc` to `dst` whose mode has no room for the document's channels (#29077).
fn admit_profile(doc: &Document, dst: &Profile) -> Result<()> {
    space_mode(dst.color_space).map_or(Ok(()), |mode| crate::channel_cmds::admit_profile_mode(doc, mode))
}

/// [`admit_profile`] for a profile conversion command, before a floating selection drops. A
/// profile that can't be resolved is left to the command.
pub(crate) fn admit_profile_command(s: &Session, id: &str, p: &Value) -> Result<()> {
    let Some(doc) = s.active().map(|st| &st.doc) else { return Ok(()) };
    if id == "color.profileMismatch" {
        let converts = matches!(p.get("action").and_then(Value::as_str), Some("convert" | "convertToWorking"));
        return if converts { admit_profile(doc, &s.color().working(doc.mode)) } else { Ok(()) };
    }
    let Some(spec) = p.get("profile").and_then(Value::as_str) else { return Ok(()) };
    s.color().resolve(spec, Some(doc), None).map_or(Ok(()), |dst| admit_profile(doc, &dst))
}

/// Optionally discard measured adjustment layers, freeze placed pixels or flatten, in one edit.
fn convert_to_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let spec = p
        .get("profile")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "edit.convertToProfile".into(), msg: "missing `profile`".into() })?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    // Also for a caller that runs it without the enabled check (#14263).
    if doc.mode == ColorMode::Bitmap {
        return Err(EngineError::Other("Convert to Profile is not available for Bitmap documents".into()));
    }
    s.color().await_working(Some(spec), doc.mode);
    s.color().await_untagged(doc);
    let dst = s.color().resolve(spec, Some(doc), None)?;
    admit_profile(doc, &dst)?;
    let intent = intent_or(p, s.color().settings.intent())?;
    let bpc = bool_param(p, "bpc", s.color().settings.bpc);
    let flatten = profile_option(p, "flatten")?;
    let rasterize = profile_option(p, "rasterizePlaced")?;
    let dither = profile_option(p, "dither")?;
    let discard_adjustments = match p.get("adjustmentLayers") {
        None => false,
        Some(Value::String(choice)) if choice == "keep" => false,
        Some(Value::String(choice)) if choice == "discard" => true,
        _ => return Err(EngineError::BadParams { cmd: "edit.convertToProfile".into(), msg: "`adjustmentLayers` must be `keep` or `discard`".into() }),
    };
    // A document tagged with a profile of the same colours as the destination needs no colour
    // conversion (compared by colour, not bytes). Without Flatten or Rasterize it stays as it is,
    // with no history state, as in the reference application (#14261); with either, that still
    // runs as before. An untagged document is still converted and tagged, and an Indexed, Duotone
    // or Multichannel one still goes through the conversion that changes its mode; none of those
    // was measured (a Bitmap one is refused above). The embedded profile itself is compared, so one that can't be read
    // or doesn't fit the mode is still replaced.
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let measured = matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Grayscale | ColorMode::Lab);
    let embedded = embedded_profile(doc);
    let same = measured && embedded.is_some_and(|p| p.same_colors(&dst));
    // The fallback for an untagged document is Color Settings' working space, the space it is
    // shown in (#14224); a tagged document keeps the embedded profile, as `document_profile` picks.
    let untagged = s.color().untagged_profile(doc);
    if same && !flatten && !rasterize {
        return Ok(json!({ "profile": dst.description, "mode": format!("{:?}", doc.mode), "intent": intent.id(), "bpc": bpc, "converted": false }));
    }
    // Only this measured path opts in to removing the measured color adjustments (#19228).
    // Other adjustment kinds, source/destination modes and depths retain existing behavior,
    // even with `discard`.
    let discard_measured_adjustments = discard_adjustments && doc.mode == ColorMode::Rgb && doc.depth == SampleType::U8 && dst.color_space == ColorSpace::Gray;
    let mut lost = Vec::new();
    s.edit("Convert to Profile", |doc, active| {
        // The destination is never Indexed: a transparent Index layer is freed of its Indexed-only locks.
        clear_indexed_only_locks(doc, ColorMode::Rgb);
        if flatten {
            // Flatten consumes the displayed image; discarded hidden objects need no source read.
            flatten_for_conversion(doc, active, "edit.convertToProfile")?;
        } else {
            if discard_measured_adjustments {
                let ids = profile_discarded_adjustments(doc)?;
                if !ids.is_empty() {
                    let clips = crate::clip_group::Before::read(doc, &ids);
                    for id in ids {
                        doc.remove(id).ok_or(EngineError::NoLayer(id))?;
                    }
                    crate::clip_group::settle(doc, &[], &clips, false);
                    if doc.layers.is_empty() {
                        // Discard still converts an adjustment-only document; keep its required layer
                        // as transparent pixels, in this same edit, rather than cancelling conversion.
                        let layer = Layer::raster("Layer 1", doc.pixel_format());
                        *active = Some(layer.id);
                        doc.layers.push(layer);
                    }
                }
                if active.is_some_and(|id| doc.layer(id).is_none()) {
                    *active = doc.layers.last().map(|layer| layer.id);
                }
            }
            if rasterize {
                prepare_profile_smart_layers(doc, true)?;
            }
        }
        if same {
            // The colours stay, but the destination is the profile asked for: an embedded one of
            // the same colours with other bytes (another name, another date) is replaced, as the
            // conversion would have, so the reply's profile is the document's.
            doc.icc_profile = Some(dst.to_bytes());
            return Ok(());
        }
        lost = space_mode(dst.color_space).map(|to| crate::adjust_params::light_loss(doc, to)).unwrap_or_default();
        if dither { profile_dither::convert(doc, &untagged, &dst, intent, bpc) } else { convert_document_from(doc, &untagged, &dst, intent, bpc) }
    })?;
    let d = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let result = json!({ "profile": dst.description, "mode": format!("{:?}", d.mode), "intent": intent.id(), "bpc": bpc, "converted": true });
    Ok(crate::adjust_params::with_warnings(result, lost))
}

fn profile_info(s: &mut Session, p: &Value) -> Result<Value> {
    let builtins: Vec<Value> =
        Builtin::ALL.iter().map(|b| json!({ "id": b.id(), "description": b.description(), "colorSpace": format!("{:?}", b.profile().color_space) })).collect();
    let doc = s.active().map(|d| d.doc.clone());
    let info = match p.get("profile").and_then(Value::as_str) {
        Some(spec) => {
            let prof = resolve_profile(spec, doc.as_deref(), None)?;
            Some(profile_json(&prof))
        }
        None => doc.as_deref().map(|d| {
            let mut j = profile_json(&s.color().document_profile(d));
            j["embedded"] = json!(d.icc_profile.is_some());
            j
        }),
    };
    Ok(json!({ "profile": info, "builtins": builtins }))
}

/// The proof profile `spec` names for `doc`, the `working…` specs read from Color Settings.
fn proof_profile(s: &Session, spec: &str, doc: &Document) -> Result<Arc<Profile>> {
    // An automation gate means the caller only holds directory capabilities, which do not cover a
    // working space stored as a profile file (as in `convert_mode`).
    if s.authorize.is_some() && s.color().working_reads_file(Some(spec), ColorMode::Cmyk) {
        return Err(EngineError::Other(format!(
            "the working space in Color Settings is a profile file, which automation can't read; pass a built-in `profile` (for example `{}`)",
            Builtin::CoatedCmyk.id()
        )));
    }
    s.color().resolve(spec, Some(doc), Some(ColorMode::Cmyk))
}

fn proof_setup(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (id, doc) = (st.doc.id, st.doc.clone());
    let raw = p.get("profile").and_then(Value::as_str).unwrap_or("working-cmyk");
    let preset = crate::proof_sim::ProofPreset::from_id(raw);
    let name = if preset.is_some() { "srgb" } else { raw }.to_string();
    // The setup's own profile stays when it names a file that is gone, so OK in the dialog keeps
    // it as it is (#27936); another profile that cannot be read is refused.
    let profile = match proof_profile(s, &name, &doc) {
        Ok(profile) => profile,
        // A Color Blindness or Legacy Macintosh RGB proof keeps the setup's profile too; the plates name Working CMYK.
        // Under an automation gate nothing falls back: the setup is not read (that could read the working space's file)
        // and the refusal stands.
        Err(e) if s.authorize.is_some() => return Err(e),
        Err(e) => {
            let current = s.color().proof(id).setup;
            if current.name == name { current.profile } else { return Err(e) }
        }
    };
    let intent = intent_param(p)?;
    let setup = ProofSetup {
        name,
        profile,
        intent,
        bpc: bool_param(p, "bpc", true),
        simulate_paper: bool_param(p, "simulatePaper", false),
        kind: crate::proof_sim::ProofKind::Profile,
        preset,
    };
    let pv = s.color_mut().proof_mut_replacing(id);
    pv.setup = setup.clone();
    // Choosing a proof condition shows it, as the fixed presets do.
    pv.enabled = true;
    Ok(
        json!({ "profile": setup.profile.description, "intent": setup.intent.id(), "bpc": setup.bpc, "simulatePaper": setup.simulate_paper, "proofColors": pv.enabled }),
    )
}

/// [`ColorState::proof`] for a command. Automation can't read a working space stored as a profile file (as in
/// [`proof_setup`]): a document without a setup of its own is then proofed with the built-in profile, which the View
/// commands name in their result.
pub(crate) fn session_proof(s: &Session, id: DocId) -> ProofView {
    let file = s.authorize.is_some() && s.color().proof_ref(id).is_none() && s.color().working_reads_file(None, ColorMode::Cmyk);
    if file { ProofView { gamut_threshold: craft_cms::gamut::DEFAULT_THRESHOLD, ..Default::default() } } else { s.color().proof(id) }
}

/// Gives the document the proofing state a command starts from ([`session_proof`]), when it has none.
pub(crate) fn settle_proof(s: &mut Session, id: DocId) {
    if s.color().proof_ref(id).is_none() {
        let proof = session_proof(s, id);
        s.color_mut().proofs.insert(id, proof);
    }
}

/// The proof a document without one keeps when the working CMYK changes: [`session_proof`], except that automation, which
/// can't read a profile file, keeps what was already read of it, as the document was shown.
fn kept_proof(s: &Session, id: DocId) -> ProofView {
    let mut proof = session_proof(s, id);
    if s.authorize.is_some()
        && s.color().working_reads_file(None, ColorMode::Cmyk)
        && let Some(read) = s.color().read_working_cmyk()
    {
        proof.setup.profile = read;
    }
    proof
}

/// Replaces the Color Settings. Documents that are open keep the proof profile they had: only documents opened later
/// start with a new working CMYK (#30841).
pub(crate) fn replace_settings(s: &mut Session, next: ColorSettings) {
    if next.working_cmyk != s.color().settings.working_cmyk {
        let open: Vec<DocId> = s.documents().iter().map(|st| st.doc.id).collect();
        for id in open {
            if s.color().proof_ref(id).is_none() {
                let proof = kept_proof(s, id);
                s.color_mut().proofs.insert(id, proof);
            }
        }
    }
    s.color_mut().settings = next;
    s.color().release_unnamed_holds();
}

fn proof_colors(s: &mut Session, p: &Value) -> Result<Value> {
    let id = s.active().ok_or(EngineError::NoDocument)?.doc.id;
    settle_proof(s, id);
    let pv = s.color_mut().proof_mut(id);
    pv.enabled = p.get("on").and_then(Value::as_bool).unwrap_or(!pv.enabled);
    Ok(json!({ "on": pv.enabled, "profile": pv.setup.profile.description }))
}

fn gamut_warning(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::proof_sim::ProofKind;

    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = st.doc.clone();
    // Resolved before anything changes, so a refused or unreadable override leaves the warning as it was.
    let other = p.get("profile").and_then(Value::as_str).map(|spec| proof_profile(s, spec, &doc)).transpose()?;
    settle_proof(s, doc.id);
    let pv = s.color_mut().proof_mut(doc.id);
    pv.gamut_warning = p.get("on").and_then(Value::as_bool).unwrap_or(!pv.gamut_warning);
    if let Some(t) = p.get("threshold").and_then(Value::as_f64) {
        pv.gamut_threshold = t.max(0.0) as f32;
    }
    let mut setup = pv.setup.clone();
    let (on, threshold) = (pv.gamut_warning, pv.gamut_threshold);
    if let Some(profile) = other {
        setup.profile = profile;
        setup.kind = ProofKind::Profile;
    }
    let (_, count) = s.color().gamut_mask(&doc, &setup, threshold)?;
    // 64 bits: a document may hold more pixels than a 32-bit `usize` (wasm) counts.
    let total = u64::from(doc.size.width) * u64::from(doc.size.height);
    let (key, target) = match setup.kind {
        ProofKind::Protanopia => ("kind", setup.kind.id()),
        _ => ("profile", setup.profile.description.as_str()),
    };
    Ok(json!({ "on": on, (key): target, "threshold": threshold, "outOfGamut": count, "fraction": count as f64 / total.max(1) as f64 }))
}

/// Edit › Color Settings: read or change working spaces, policies and conversion options.
fn color_settings(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.colorSettings";
    let mut next = s.color().settings.clone();
    if p.get("reset").and_then(Value::as_bool) == Some(true) {
        next = ColorSettings::default();
    }
    // Settings menu (#14229): a named setup loads its values; the params below then change
    // them, and the name stays only while they still match the setup.
    let preset = match p.get("preset") {
        None => None,
        Some(Value::String(name)) if is_settings_preset(name) => Some(name.as_str()),
        Some(v) => {
            return Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("`preset` must be {CUSTOM_SETTINGS} or one of: {} (got {v})", COLOR_SETTINGS_PRESETS.join(", ")),
            });
        }
    };
    let str_of = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    let monitor_profile = match str_of("monitorProfile") {
        Some(v) if is_custom_rgb_spec(&v) => Some(CustomRgb::from_spec(&v).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?.to_spec()),
        other => other,
    };
    let setup = match preset {
        Some(name) if name != CUSTOM_SETTINGS => {
            // "Monitor Color" follows a Monitor Profile changed in the same call.
            let mut from = next.clone();
            if let Some(m) = &monitor_profile {
                from.monitor_profile = m.clone();
            }
            s.color().preset_settings(&from, name)
        }
        _ => None,
    };
    if let Some(setup) = &setup {
        next = setup.clone();
    }
    match p.get("workingRgb") {
        None | Some(Value::Null) => {}
        Some(Value::String(v)) if is_custom_rgb_spec(v) => {
            let custom = CustomRgb::from_spec(v).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
            next.working_rgb = custom.to_spec();
        }
        Some(Value::String(v)) => next.working_rgb = v.clone(),
        Some(v @ Value::Object(_)) => {
            let custom = CustomRgb::from_json(v).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
            custom.build_profile().map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
            next.working_rgb = custom.to_spec();
        }
        Some(other) => {
            return Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("`workingRgb` must be a profile id, .icc path, or custom RGB object (got {other})"),
            });
        }
    }
    if let Some(v) = str_of("workingCmyk") {
        next.working_cmyk = v;
    }
    if let Some(v) = str_of("workingGray") {
        next.working_gray = v;
    }
    if let Some(v) = monitor_profile {
        next.monitor_profile = v;
    }
    for (k, slot) in [("policyRgb", &mut next.policy_rgb), ("policyCmyk", &mut next.policy_cmyk), ("policyGray", &mut next.policy_gray)] {
        if let Some(v) = p.get(k).and_then(Value::as_str) {
            *slot = Policy::parse(v).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`{k}` must be preserve|convert|off") })?;
        }
    }
    for (k, slot) in [
        ("askOnMismatch", &mut next.ask_on_mismatch),
        ("askOnPaste", &mut next.ask_on_paste),
        ("askOnMissing", &mut next.ask_on_missing),
        ("bpc", &mut next.bpc),
        ("dither", &mut next.dither),
    ] {
        if let Some(v) = p.get(k).and_then(Value::as_bool) {
            *slot = v;
        }
    }
    if let Some(v) = str_of("intent") {
        next.intent = Intent::parse(&v).map(|i| i.id().to_string()).unwrap_or(v);
    }
    // A bool is the checkbox alone (the field keeps its value); a number in range is the field's
    // value and checks the box, as typing into the field does. `blendTextGammaOn` sets the box
    // after that, so the dialog can send a value with the box off.
    let max = f64::from(photocraft_compose::psblend::MAX_TEXT_GAMMA);
    match p.get("blendTextGamma") {
        Some(Value::Bool(on)) => next.blend_text_gamma_on = *on,
        Some(v) => {
            let g = v
                .as_f64()
                .filter(|g| (f64::from(MIN_TEXT_GAMMA)..=max).contains(g))
                .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`blendTextGamma` must be {MIN_TEXT_GAMMA:.2}..{max:.2} or a bool") })?;
            // Two decimals, as the field shows it.
            next.blend_text_gamma = ((g * 100.0).round() / 100.0) as f32;
            next.blend_text_gamma_on = true;
        }
        None => {}
    }
    match p.get("blendTextGammaOn") {
        Some(Value::Bool(on)) => next.blend_text_gamma_on = *on,
        Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`blendTextGammaOn` must be a bool".into() }),
        None => {}
    }
    if let Some(v) = p.get("spotDotGain") {
        let max = f64::from(photocraft_compose::multichannel::MAX_SPOT_DOT_GAIN);
        let g = v
            .as_f64()
            .filter(|g| (0.0..=max).contains(g))
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`spotDotGain` must be a dot gain of 0..{max} %") })?;
        next.spot_dot_gain = g as f32;
    }
    // Desaturate Monitor Colors By, as Blend Text Colors Using Gamma: a bool is the checkbox alone,
    // a whole percent 0 to 100 is the field's value and checks the box (a fraction rounds, as the
    // field rounds it); `desaturateMonitorColorsOn` then sets the box (#14244).
    match p.get("desaturateMonitorColors") {
        Some(Value::Bool(on)) => next.desaturate_monitor_colors_on = *on,
        Some(v) => {
            let max = f64::from(MAX_MONITOR_DESATURATION);
            let n = v.as_f64().filter(|n| (0.0..=max).contains(n)).ok_or_else(|| EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("`desaturateMonitorColors` must be a percent 0..{MAX_MONITOR_DESATURATION} or a bool"),
            })?;
            next.desaturate_monitor_colors = n.round() as u32;
            next.desaturate_monitor_colors_on = true;
        }
        None => {}
    }
    match p.get("desaturateMonitorColorsOn") {
        Some(Value::Bool(on)) => next.desaturate_monitor_colors_on = *on,
        Some(_) => return Err(EngineError::BadParams { cmd: cmd.into(), msg: "`desaturateMonitorColorsOn` must be a bool".into() }),
        None => {}
    }
    next.preset = match (preset, &setup) {
        (_, Some(setup)) if same_setup(&next, setup) => setup.preset.clone(),
        (Some(_), _) => CUSTOM_SETTINGS.into(),
        // No preset given: any change but the monitor profile makes the values Custom.
        (None, _) => {
            let old = &s.color().settings;
            let unchanged = ColorSettings { monitor_profile: old.monitor_profile.clone(), preset: old.preset.clone(), ..next.clone() } == *old;
            // "Monitor Color" takes its working RGB from the monitor profile, so a new monitor
            // profile keeps the name only while the setup still is what it would set now.
            let still_monitor_color = old.preset != MONITOR_COLOR || s.color().preset_settings(&next, MONITOR_COLOR).is_some_and(|m| same_setup(&next, &m));
            if unchanged && still_monitor_color && is_settings_preset(&old.preset) { old.preset.clone() } else { CUSTOM_SETTINGS.into() }
        }
    };
    validate_settings(&next).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
    if next != s.color().settings {
        photocraft_compose::psblend::set_text_gamma(next.text_gamma());
        photocraft_compose::multichannel::set_spot_dot_gain(next.spot_dot_gain);
        replace_settings(s, next);
        // Persisted with the preferences.
        s.prefs.edit(|_| ());
    }
    let c = &s.color().settings;
    let desc = |m: ColorMode| s.color().working(m).description.clone();
    let custom_rgb = is_custom_rgb_spec(&c.working_rgb).then(|| CustomRgb::from_spec(&c.working_rgb).ok()).flatten();
    Ok(json!({
        "settings": c,
        "preset": c.preset,
        "working": {"rgb": desc(ColorMode::Rgb), "cmyk": desc(ColorMode::Cmyk), "gray": desc(ColorMode::Grayscale)},
        "customRgb": custom_rgb,
        "monitor": s.color().monitor().description,
        "monitorDetected": !s.color().displays.is_empty(),
        "monitorStatus": s.color().monitor_status(),
        "displays": s.color().display_statuses(),
    }))
}

/// Resolve an embedded-profile mismatch reported when opening (the "Embedded Profile
/// Mismatch" dialog): keep the embedded profile, convert to the working space, or discard it.
fn profile_mismatch(s: &mut Session, p: &Value) -> Result<Value> {
    let action = p.get("action").and_then(Value::as_str).unwrap_or("preserve");
    let mode = s.active().ok_or(EngineError::NoDocument)?.doc.mode;
    match action {
        "preserve" | "useEmbedded" => Ok(json!({"action": "kept"})),
        "convert" | "convertToWorking" => {
            s.color().await_working(None, mode);
            let dst = s.color().working(mode);
            admit_profile(&s.active().ok_or(EngineError::NoDocument)?.doc, &dst)?;
            let (intent, bpc) = (s.color().settings.intent(), s.color().settings.bpc);
            // An untagged document answers this dialog in its working space, not in the built-in
            // default (#14224); a tagged one keeps its embedded profile.
            let untagged = s.color().untagged_profile(&s.active().ok_or(EngineError::NoDocument)?.doc);
            s.edit("Convert to Working RGB", |doc, _| convert_document_from(doc, &untagged, &dst, intent, bpc))?;
            Ok(json!({"action": "converted", "profile": dst.description}))
        }
        "discard" | "off" => {
            s.edit("Discard Profile", |doc, _| {
                doc.icc_profile = None;
                Ok(())
            })?;
            Ok(json!({"action": "discarded"}))
        }
        "assignWorking" => {
            s.color().await_working(None, mode);
            let w = s.color().working(mode);
            s.edit("Assign Profile", |doc, _| {
                doc.icc_profile = Some(w.to_bytes());
                Ok(())
            })?;
            Ok(json!({"action": "assigned", "profile": w.description}))
        }
        other => Err(EngineError::BadParams {
            cmd: "color.profileMismatch".into(),
            msg: format!("unknown action `{other}` (preserve|convert|discard|assignWorking)"),
        }),
    }
}

/// Colour management on a session: its [`ColorState`] (a session slot of this module) and opening
/// documents under the Color Settings policy.
pub trait ColorExt {
    /// Colour management state: proofing, monitor profiles, display transforms.
    fn color(&self) -> &ColorState;
    /// Colour management state, to change it.
    fn color_mut(&mut self) -> &mut ColorState;
    /// Add a document read from a file, applying the Color Settings policy first (preserve,
    /// convert to the working space, or discard the embedded profile). Returns the document
    /// index and a report (`action`, `mismatch`, `ask`) the UI can turn into a prompt.
    fn open_document(&mut self, doc: Document, path: Option<String>) -> (usize, Value);
}

impl ColorExt for Session {
    fn color(&self) -> &ColorState {
        self.slot_or_default::<ColorState>()
    }
    fn color_mut(&mut self) -> &mut ColorState {
        self.slot_or_default_mut::<ColorState>()
    }
    fn open_document(&mut self, mut doc: Document, path: Option<String>) -> (usize, Value) {
        let report = self.color().open_policy(&mut doc, self.prefs().file_handling.ignore_exif_profile_tag);
        let i = self.add_document(doc, path);
        if let Some(st) = self.active_mut() {
            crate::fx_view_cmds::collapse_all(st);
        }
        (i, report)
    }
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr, $journal:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: $journal }
    };
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr, $journal:expr, $sc:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: Some($sc), params: $params, enabled: $en, run: $run, journal: $journal }
    };
}

/// Colour management command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "edit.assignProfile",
            "Assign Profile…",
            ["Edit"],
            r##"{"profile":"working|srgb|display-p3|adobe-rgb-compat|prophoto-compat|linear-srgb|rec2020|gray-gamma-2.2|sgray|dot-gain-20-compat|lab-d50|coated-cmyk|none" (or a path to an .icc file)} (`document` = the document's own profile, replaced by the working one when its tag cannot be read; `embedded` = keep the document's tag byte for byte, even one that cannot be read)"##,
            assign_profile_enabled,
            assign_profile,
            true
        ),
        spec!(
            "edit.convertToProfile",
            "Convert to Profile…",
            ["Edit"],
            r##"{"profile":"srgb|display-p3|adobe-rgb-compat|prophoto-compat|linear-srgb|rec2020|gray-gamma-2.2|sgray|lab-d50|coated-cmyk|working" (or a path to an .icc file),"intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true,"dither":bool=false (deterministic color quantization for 8-bit profile changes),"flatten":bool=false (flatten in the source profile before conversion),"rasterizePlaced":bool=false (freeze displayed Smart Object pixels; flatten takes precedence),"adjustmentLayers":"keep|discard"="keep" (discard Hue/Saturation, Color Balance, Vibrance and Black & White layers for RGB8-to-Gray; flatten takes precedence)}"##,
            convert_profile_enabled,
            convert_to_profile,
            true
        ),
        spec!(
            "edit.colorSettings",
            "Color Settings…",
            ["Edit"],
            r##"{"preset":"Custom|Europe General Purpose 3|Europe Prepress 3|Europe Web/Internet 2|Monitor Color|Japan Color for Newspaper|Japan General Purpose 2|Japan Magazine Advertisement Color|Japan Prepress 2|Japan Web/Internet|North America General Purpose 2|North America Newspaper|North America Prepress 2|North America Web/Internet","workingRgb":"srgb|display-p3|adobe-rgb-compat|prophoto-compat|linear-srgb|rec2020"|{"name":str,"gamma":0.75..3.00,"white":[x,y],"red":[x,y],"green":[x,y],"blue":[x,y]},"workingCmyk":"coated-cmyk|coated-fogra39","workingGray":"dot-gain-20-compat|sgray|gray-gamma-2.2","policyRgb":"preserve|convert|off","policyCmyk":"preserve|convert|off","policyGray":"preserve|convert|off","askOnMismatch":bool=true,"askOnPaste":bool=true,"askOnMissing":bool=false,"intent":"relative|perceptual|saturation|absolute","blendTextGamma":1.0..3.0|bool=1.45,"blendTextGammaOn":bool=true,"spotDotGain":0..49=20,"desaturateMonitorColors":0..100|bool=20,"desaturateMonitorColorsOn":bool=false,"bpc":bool=true,"dither":bool=true,"monitorProfile":"auto|srgb|display-p3|adobe-rgb-compat|prophoto-compat|rec2020","reset":bool=false} (preset = the Settings menu: a named setup sets the working spaces, policies, Ask boxes and intent, Black Point Compensation and Dither on and Blend Text Colors Using Gamma 1.45, then the other params change those values; the reply's `preset` is that name while the values still match it, else Custom, as after any change made without `preset`; workingRgb also accepts a custom RGB object (non-blank name, gamma 0.75..3.00 with two decimals, white/red/green/blue chromaticities [x,y] or {"x":x,"y":y} in 0..1 with y>0, four decimals and x+y<=1, non-degenerate primary triangle with white strictly inside) or the canonical `custom-rgb;...` spec string returned in `settings.workingRgb`, which builds an RGB display profile whose description is the name and is read back in `customRgb`; desaturateMonitorColors = Desaturate Monitor Colors By: a whole percent the canvas display is desaturated by while desaturateMonitorColorsOn is set (a number also sets it), document pixels and exports unchanged; spotDotGain = the Spot working space: the dot gain, in % at a 50 % dot, that spot channel previews add, as Photoshop's Spot menu (Dot Gain 10–30 %, or a custom value); working spaces and the monitor profile also accept .icc paths, including profiles copied into the app's Profiles folder by edit.importProfile; monitor `auto` = the main display's profile when the platform provides it, else sRGB; the reply's `monitorStatus` says which profile is in use and why: source auto|manual|fallback, reason)"##,
            always,
            color_settings,
            true,
            "Cmd+Shift+K"
        ),
        spec!(
            "color.profileMismatch",
            "Embedded Profile Mismatch",
            [],
            r##"{"action":"preserve|convert|discard|assignWorking"}"##,
            has_doc,
            profile_mismatch,
            true
        ),
        spec!("edit.profileInfo", "Profile Info", [], r##"{"profile":"<builtin id>|document|/path/to/profile.icc"=document}"##, always, profile_info, false),
        spec!(
            "view.proofSetup",
            "Proof Setup…",
            [],
            r##"{"profile":"working-cmyk|srgb|display-p3|adobe-rgb-compat|prophoto-compat|linear-srgb|rec2020|gray-gamma-2.2|sgray|lab-d50|coated-cmyk" (or a path to an .icc file, including one imported with edit.importProfile)="working-cmyk","intent":"perceptual|relative|saturation|absolute"="relative","bpc":bool=true,"simulatePaper":bool=false}"##,
            has_doc,
            proof_setup,
            false
        ),
        spec!("view.proofColors", "Proof Colors", ["View"], r##"{"on":bool=toggle}"##, has_doc, proof_colors, false, "Cmd+Y"),
        spec!(
            "view.gamutWarning",
            "Gamut Warning",
            ["View"],
            r##"{"on":bool=toggle,"threshold":deltaE=4,"profile":"<proof profile override>"}"##,
            has_doc,
            gamut_warning,
            false,
            "Cmd+Shift+Y"
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    /// Image › Mode to CMYK keeps a filled background's shared tile shared (#4531): one
    /// converted tile for the whole grid, the same colour everywhere.
    #[test]
    fn mode_conversion_keeps_shared_tiles_shared() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2048, "height": 1024, "background": "white"})).unwrap();
        let distinct = |s: &Session| {
            let doc = &s.active().unwrap().doc;
            let surf = doc.layers[0].surface().unwrap();
            let mut seen: Vec<_> = surf.tiles().map(|(_, t)| std::sync::Arc::as_ptr(t)).collect();
            seen.sort();
            seen.dedup();
            (seen.len(), surf.tile_count())
        };
        let (before, count) = distinct(&s);
        s.execute("image.mode.cmyk", json!({})).unwrap();
        let (after, count_after) = distinct(&s);
        assert_eq!((after, count_after), (before, count), "{before} distinct of {count} before");
        let doc = &s.active().unwrap().doc;
        let surf = doc.layers[0].surface().unwrap();
        assert_eq!(surf.pixel(5, 5), surf.pixel(2000, 1000), "the same converted white everywhere");
    }

    fn session(mode: &str, depth: u32) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 32, "mode": mode, "depth": depth})).unwrap();
        s
    }

    fn paint_rgb(s: &mut Session) {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            let surf = l.surface_mut().unwrap();
            surf.fill_rect(Rect::new(0, 0, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
            surf.fill_rect(Rect::new(16, 0, 32, 16), &[0.0, 0.0, 1.0, 1.0]);
            surf.fill_rect(Rect::new(32, 0, 48, 16), &[0.5, 0.5, 0.5, 0.5]);
            l.mask = Some(photocraft_doc::LayerMask::reveal_all());
            Ok(())
        })
        .unwrap();
    }

    fn doc(s: &Session) -> &Document {
        &s.active().unwrap().doc
    }

    #[test]
    fn mode_conversions_all_depths_with_undo() {
        for depth in [8, 16, 32] {
            let mut s = session("rgb", depth);
            paint_rgb(&mut s);
            let before = doc(&s).layers[1].surface().unwrap().pixel(40, 8);
            s.execute("image.mode.cmyk", json!({})).unwrap();
            let d = doc(&s);
            assert_eq!(d.mode, ColorMode::Cmyk);
            assert_eq!(d.icc_profile.as_deref(), Some(&*Builtin::CoatedCmyk.profile().to_bytes()), "tagged with the destination");
            let l = &d.layers[1];
            assert_eq!(l.surface().unwrap().format().mode, ColorMode::Cmyk);
            assert_eq!(l.mask.as_ref().unwrap().surface.format().mode, ColorMode::Grayscale, "masks untouched");
            let gray = l.surface().unwrap().pixel(40, 8);
            assert!((gray[4] - 0.5).abs() < 1e-2, "alpha kept: {gray:?}");
            assert!(gray[..4].iter().all(|v| (0.0..=1.0).contains(v)));
            // Red goes to M+Y heavy separation.
            let red = l.surface().unwrap().pixel(8, 8);
            assert!(red[1] > 0.7 && red[2] > 0.7 && red[0] < 0.2, "{depth}: {red:?}");
            // Background white → no ink.
            let bg = d.layers[0].surface().unwrap().pixel(60, 30);
            assert!(bg[..4].iter().all(|v| *v < 0.01), "{bg:?}");
            s.execute("image.mode.lab", json!({})).unwrap();
            let lab = doc(&s).layers[1].surface().unwrap().pixel(40, 8);
            assert!((lab[1] - 128.0 / 255.0).abs() < 0.03 && (lab[2] - 128.0 / 255.0).abs() < 0.03, "{lab:?}");
            s.execute("image.mode.grayscale", json!({"intent": "perceptual"})).unwrap();
            s.execute("image.mode.rgb", json!({})).unwrap();
            let after = doc(&s).layers[1].surface().unwrap().pixel(40, 8);
            assert!((after[0] - before[0]).abs() < 0.04 && (after[0] - after[2]).abs() < 0.01, "{depth}: {before:?} -> {after:?}");
            for _ in 0..4 {
                s.execute("edit.undo", json!({})).unwrap();
            }
            assert_eq!(doc(&s).mode, ColorMode::Rgb);
            assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(40, 8), before);
        }
    }

    #[test]
    fn rgb_lab_rgb_roundtrip_16bit() {
        let mut s = session("rgb", 16);
        paint_rgb(&mut s);
        let before = doc(&s).layers[1].surface().unwrap().pixel(8, 8);
        s.execute("image.mode.lab", json!({})).unwrap();
        s.execute("image.mode.rgb", json!({})).unwrap();
        let after = doc(&s).layers[1].surface().unwrap().pixel(8, 8);
        for k in 0..3 {
            assert!((before[k] - after[k]).abs() < 1.0 / 255.0, "{before:?} -> {after:?}");
        }
    }

    #[test]
    fn assign_and_convert_profile() {
        let mut s = session("rgb", 8);
        paint_rgb(&mut s);
        s.execute("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
        assert_eq!(document_profile(doc(&s)).description, "Display P3");
        let px = doc(&s).layers[1].surface().unwrap().pixel(8, 8);
        assert_eq!(px, vec![1.0, 0.0, 0.0, 1.0], "assign does not change pixels");
        assert!(s.execute("edit.assignProfile", json!({"profile": "coated-cmyk"})).is_err(), "wrong colour space");
        s.execute("edit.convertToProfile", json!({"profile": "srgb", "intent": "relative"})).unwrap();
        let px = doc(&s).layers[1].surface().unwrap().pixel(8, 8);
        assert!(px[0] > 0.99 && px[1] < 0.01, "P3 red clips to sRGB red: {px:?}");
        s.execute("edit.convertToProfile", json!({"profile": "coated-cmyk", "intent": "perceptual"})).unwrap();
        assert_eq!(doc(&s).mode, ColorMode::Cmyk);
        s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
        assert!(doc(&s).icc_profile.is_none());
        let info = s.execute("edit.profileInfo", json!({})).unwrap();
        assert_eq!(info["profile"]["colorSpace"], "Cmyk");
        assert!(info["builtins"].as_array().unwrap().len() >= 10);
        assert!(s.execute("edit.convertToProfile", json!({"profile": "nope"})).is_err());
    }

    /// Assigning the document's own profile with `embedded` keeps a tag that cannot be read (corrupt bytes, or another colour space) as it is, while `document`
    /// replaces it with the working profile as it always did; a tag that reads is assigned as it is by both, and
    /// `embedded` on an untagged document is refused.
    #[test]
    fn assigning_the_document_profile_keeps_a_tag_that_cannot_be_read() {
        let mut s = session("rgb", 8);
        let cmyk = Builtin::CoatedCmyk.profile().to_bytes();
        for tag in [std::sync::Arc::new(b"not an icc profile".to_vec()), cmyk] {
            std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(tag.clone());
            s.execute("edit.assignProfile", json!({"profile": "document"})).unwrap();
            assert_ne!(doc(&s).icc_profile.as_deref(), Some(&*tag), "`document` replaces the unreadable tag");
            assert!(embedded_profile(doc(&s)).is_some(), "with a profile that reads");
            std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(tag.clone());
            s.execute("edit.assignProfile", json!({"profile": "embedded"})).unwrap();
            assert_eq!(doc(&s).icc_profile.as_deref(), Some(&*tag), "`embedded` keeps the unreadable tag");
        }
        s.execute("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
        let readable = doc(&s).icc_profile.clone();
        for spec in ["document", "embedded"] {
            s.execute("edit.assignProfile", json!({"profile": spec})).unwrap();
            assert_eq!(doc(&s).icc_profile, readable, "a tag that reads is assigned as it is by `{spec}`");
        }
        s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
        assert!(s.execute("edit.assignProfile", json!({"profile": "embedded"})).is_err(), "no tag to keep");
        assert!(doc(&s).icc_profile.is_none());
        s.execute("edit.assignProfile", json!({"profile": "document"})).unwrap();
        assert!(doc(&s).icc_profile.is_some(), "an untagged document gets the working profile");
    }

    #[test]
    fn fill_and_effect_colours_follow_the_mode() {
        let mut s = session("rgb", 8);
        s.edit("fill layer", |doc, _| {
            let mut l = Layer::new("Fill", LayerContent::Fill(Fill::Solid(Color::rgb(0.0, 0.0, 1.0))));
            l.effects.items.push(Effect::default_drop_shadow());
            doc.layers.push(l);
            Ok(())
        })
        .unwrap();
        s.execute("image.mode.cmyk", json!({})).unwrap();
        let l = &doc(&s).layers[1];
        let LayerContent::Fill(Fill::Solid(c)) = &l.content else { panic!() };
        assert_eq!(c.mode, ColorMode::Cmyk);
        assert!(c.c[0] > 0.6, "{c:?}");
        let Effect::DropShadow(sh) = &l.effects.items[0] else { panic!() };
        assert_eq!(sh.color.mode, ColorMode::Cmyk);
    }

    #[test]
    fn gpu_matrix_shaper_keeps_special_proof_simulations_on_the_lut_path() {
        let mut s = session("rgb", 8);
        let d = doc(&s).clone();
        // These valid synthetic RGB profiles make the ordinary profile-proof pipeline
        // separable. Thus the test cannot pass just because a typical proof happens to
        // contain unsupported stages; the simulation kind must be excluded explicitly.
        let mut proof = Builtin::LinearSrgb.profile().clone();
        proof.description = "Synthetic identity-matrix proof".into();
        proof.matrix = Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        proof.trc = Some([craft_cms::Curve::Identity, craft_cms::Curve::Identity, craft_cms::Curve::Identity]);
        let proof = proof.with_encoded_bytes();
        let mut monitor = proof.clone();
        monitor.description = "Synthetic identity-matrix gamma monitor".into();
        monitor.trc = Some(std::array::from_fn(|_| craft_cms::Curve::Gamma(2.2)));
        let monitor = monitor.with_encoded_bytes();
        s.color_mut().set_displays(Ok(vec![crate::display_color::Display {
            id: 1,
            name: "Synthetic monitor".into(),
            frame: [0.0, 0.0, 800.0, 600.0],
            profile_name: None,
            icc: Some(monitor.to_bytes()),
        }]));
        let pv = s.color_mut().proof_mut(d.id);
        pv.setup.profile = Arc::new(Profile::parse(&proof.to_bytes()).unwrap());
        pv.enabled = true;
        assert!(s.color().gpu_canvas_matrix_shaper_for(&d, Some(1)).unwrap().is_some(), "ordinary profile conversion is separable");
        for command in ["view.proofSetup.legacyMacintoshRgb", "view.proofSetup.colorBlindnessProtanopia", "view.proofSetup.colorBlindnessDeuteranopia"] {
            // These commands retain the previously selected custom profile.
            s.execute(command, json!({})).unwrap();
            assert!(s.color().display_transform_for(&d, Some(1)).unwrap().gpu_matrix_shaper().is_some(), "fixture must exercise the shortcut");
            assert!(s.color().gpu_canvas_matrix_shaper_for(&d, Some(1)).unwrap().is_none(), "{command} must retain its simulation");
            assert!(s.color().gpu_canvas_lut_for(&d, 9, Some(1)).unwrap().is_some(), "{command} still has its LUT fallback");
        }
        s.execute("view.proofColors", json!({"on": false})).unwrap();
        assert!(s.color().gpu_canvas_matrix_shaper_for(&d, Some(1)).unwrap().is_some(), "disabled simulations do not block ordinary display conversion");
    }

    #[test]
    fn proofing_state_and_gamut_warning() {
        let mut s = session("rgb", 8);
        paint_rgb(&mut s);
        let id = doc(&s).id;
        assert!(!s.color().proof(id).enabled);
        s.execute("view.proofSetup", json!({"profile": "coated-cmyk", "intent": "perceptual", "simulatePaper": true})).unwrap();
        let pv = s.color().proof(id);
        assert_eq!((pv.setup.intent, pv.setup.simulate_paper), (Intent::Perceptual, true));
        s.execute("view.proofColors", json!({"on": true})).unwrap();
        assert!(s.color().proof(id).enabled);
        let d = doc(&s).clone();
        let t = s.color().display_transform(&d).unwrap();
        let mut o = [0.0f32; 3];
        t.eval(&[1.0, 1.0, 1.0], &mut o).unwrap();
        assert!(o[0] < 0.97, "paper simulation: {o:?}");
        let lut = s.color().display_lut(&d, 17).unwrap();
        assert_eq!(lut.data().len(), 17 * 17 * 17);
        s.execute("view.proofColors", json!({"on": false})).unwrap();
        let t2 = s.color().display_transform(&d).unwrap();
        t2.eval(&[1.0, 1.0, 1.0], &mut o).unwrap();
        assert!(o.iter().all(|v| (v - 1.0).abs() < 1e-3), "no proof: identity-ish {o:?}");
        // Saturated sRGB blue is outside coated CMYK; mid gray and white are inside.
        let r = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
        assert!(r["on"].as_bool().unwrap());
        let (mask, count) = gamut_mask(&d, &s.color().proof(id).setup, 4.0).unwrap();
        assert_eq!(r["outOfGamut"].as_u64().unwrap() as usize, count);
        let w = d.size.width as usize;
        assert_eq!(mask[8 * w + 20], 255, "blue out of gamut");
        assert_eq!(mask[8 * w + 40], 0, "gray in gamut");
        assert_eq!(mask[30 * w + 60], 0, "white in gamut");
    }

    #[test]
    fn gray_and_cmyk_composite_profiles() {
        let s = session("gray", 8);
        let p = composite_profile(doc(&s));
        assert_eq!(p.color_space, ColorSpace::Rgb);
        let t = s.color().display_transform(doc(&s)).unwrap();
        let mut o = [0.0f32; 3];
        t.eval(&[0.5, 0.5, 0.5], &mut o).unwrap();
        // The default working gray (Dot Gain 20 %-compatible, gamma 1.732) shows gray 0.5 as the
        // sRGB value of linear 0.5^1.732, as Photoshop does: lighter than sGray's 0.5.
        let want = photocraft_color::convert::linear_to_srgb(0.5f32.powf(1.732));
        assert!(o.iter().all(|v| (v - want).abs() < 2e-3), "Dot Gain 20 % gray displays as {want}: {o:?}");
        let s = session("cmyk", 8);
        assert_eq!(composite_profile(doc(&s)).description, "sRGB IEC61966-2.1");
    }

    /// `cargo test -p photocraft-engine --release -- --ignored bench_cmyk --nocapture`
    #[test]
    #[ignore]
    fn bench_cmyk_conversion_6016() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 6016, "height": 6016, "mode": "rgb", "depth": 8})).unwrap();
        s.edit("noise", |doc, _| {
            let r = doc.bounds();
            let surf = doc.layers[0].surface_mut().unwrap();
            let mut bytes = vec![0u8; r.width() as usize * r.height() as usize * 4];
            let mut x = 1u32;
            for px in bytes.as_chunks_mut::<4>().0 {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                px.copy_from_slice(&[x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]);
            }
            surf.write_interleaved(r, &bytes);
            Ok(())
        })
        .unwrap();
        let mut d = (*s.active().unwrap().doc).clone();
        let t = std::time::Instant::now();
        convert_document(&mut d, Builtin::CoatedCmyk.profile(), Intent::RelativeColorimetric, true).unwrap();
        eprintln!("convert_document alone: {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        s.execute("image.mode.cmyk", json!({})).unwrap();
        eprintln!("6016×6016 RGB8 → CMYK: {} ms", t.elapsed().as_millis());
    }
}

#[cfg(test)]
#[path = "assign_profile_enabled_modes_tests.rs"]
mod assign_profile_enabled_modes_tests;

#[cfg(test)]
#[path = "../color_settings_presets_tests.rs"]
mod color_settings_presets_tests;

#[cfg(test)]
#[path = "../color_settings_desaturate_tests.rs"]
mod color_settings_desaturate_tests;

#[cfg(test)]
#[path = "../color_settings_untagged_display_tests.rs"]
mod color_settings_untagged_display_tests;

#[cfg(test)]
#[path = "../color_settings_custom_rgb_tests.rs"]
mod color_settings_custom_rgb_tests;

#[cfg(test)]
mod settings_tests {
    use super::*;
    use crate::prefs::SavedPrefsExt;

    fn tagged(spec: &str) -> Document {
        let mut d = Document::with_background("t", photocraft_doc::Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.6, 0.9, 1.0));
        d.icc_profile = Some(Builtin::from_id(spec).unwrap().profile().to_bytes());
        d
    }

    fn desc(d: &Document) -> Option<String> {
        d.icc_profile.as_ref().map(|b| profile_from_bytes(b).unwrap().description.clone())
    }

    #[test]
    fn color_settings_validate_and_report() {
        let mut s = crate::session();
        let r = s.execute("edit.colorSettings", json!({})).unwrap();
        assert_eq!(r["settings"]["workingRgb"], "srgb");
        assert!(s.execute("edit.colorSettings", json!({"workingRgb": "coated-cmyk"})).is_err());
        assert!(s.execute("edit.colorSettings", json!({"policyRgb": "sometimes"})).is_err());
        assert!(s.execute("edit.colorSettings", json!({"intent": "vivid"})).is_err());
        let r = s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat", "intent": "perceptual", "bpc": false})).unwrap();
        assert!(r["working"]["rgb"].as_str().unwrap().starts_with("Adobe RGB"));
        assert_eq!(s.color().settings.intent(), Intent::Perceptual);
        // Settings travel with the preferences file.
        let mut t = crate::session();
        t.load_prefs_json(&s.prefs_to_json()).unwrap();
        assert_eq!(t.color().settings, s.color().settings);
    }

    // The Blend Text Colors Using Gamma test is `tests/text_gamma.rs`: it changes the
    // process-wide text gamma, which would race every unit test here that composites type.

    #[test]
    fn open_question_asks_only_when_set_and_resolve_open_applies_each_answer() {
        let mut s = crate::session();
        // Ask When Opening off: nothing to ask, mismatched or missing.
        s.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
        assert!(s.color().open_question(&tagged("adobe-rgb-compat")).is_none());
        let mut untagged = tagged("srgb");
        untagged.icc_profile = None;
        assert!(s.color().open_question(&untagged).is_none());
        // On: a mismatch asks, suggesting the policy's answer; a matching profile never asks.
        s.execute("edit.colorSettings", json!({"askOnMismatch": true, "askOnMissing": true, "policyRgb": "convert"})).unwrap();
        let q = s.color().open_question(&tagged("adobe-rgb-compat")).unwrap();
        assert_eq!((q["mismatch"].as_bool(), q["action"].as_str()), (Some(true), Some("convert")));
        assert!(q["embedded"].as_str().unwrap().starts_with("Adobe RGB"));
        assert!(s.color().open_question(&tagged("srgb")).is_none());
        assert_eq!(s.color().open_question(&untagged).unwrap()["missing"], true);
        // Asking changes nothing; the answer is applied to the document.
        let mut d = tagged("adobe-rgb-compat");
        s.color().resolve_open(&mut d, "preserve").unwrap();
        assert!(desc(&d).unwrap().starts_with("Adobe RGB"));
        s.color().resolve_open(&mut d, "convert").unwrap();
        assert_eq!(desc(&d).as_deref(), Some("sRGB IEC61966-2.1"));
        s.color().resolve_open(&mut d, "discard").unwrap();
        assert_eq!(desc(&d), None);
        s.color().resolve_open(&mut d, "assignWorking").unwrap();
        assert_eq!(desc(&d).as_deref(), Some("sRGB IEC61966-2.1"));
        assert!(s.color().resolve_open(&mut d, "explode").is_err());
    }

    #[test]
    fn open_policies() {
        let mut s = crate::session();
        // Preserve (default): an Adobe RGB file keeps its profile and asks.
        let (_, r) = s.open_document(tagged("adobe-rgb-compat"), None);
        assert_eq!((r["action"].as_str(), r["mismatch"].as_bool(), r["ask"].as_bool()), (Some("kept"), Some(true), Some(true)));
        assert!(desc(&s.active().unwrap().doc).unwrap().starts_with("Adobe RGB"));
        // Matching profiles never ask.
        let (_, r) = s.open_document(tagged("srgb"), None);
        assert_eq!(r["mismatch"], false);
        // Nor does the same space in other bytes: sRGB as Photoshop embeds it (v2, 1024-entry
        // tables) is the working sRGB, even under Convert, and the file keeps its own profile.
        s.execute("edit.colorSettings", json!({"policyRgb": "convert"})).unwrap();
        let mut v2 = Builtin::Srgb.profile().clone();
        let trc = v2.trc.clone().unwrap();
        let table = |c: &craft_cms::Curve| craft_cms::Curve::Table((0..1024).map(|i| c.eval64(f64::from(i) / 1023.0) as f32).collect());
        v2.trc = Some([table(&trc[0]), table(&trc[1]), table(&trc[2])]);
        v2.version = (2, 0x10);
        let bytes = v2.with_encoded_bytes().to_bytes();
        assert_ne!(bytes, Builtin::Srgb.profile().to_bytes());
        let mut d = tagged("srgb");
        d.icc_profile = Some(bytes.clone());
        let (_, r) = s.open_document(d, None);
        assert_eq!((r["action"].as_str(), r["mismatch"].as_bool(), r.get("ask")), (Some("kept"), Some(false), None));
        assert_eq!(s.active().unwrap().doc.icc_profile.as_ref(), Some(&bytes));
        // A 32-bit document in Photoshop's linear sRGB (a v2 profile recording the D65 display
        // white) stays linear without asking, like one tagged with our own linear sRGB.
        let mut lin = Builtin::LinearSrgb.profile().clone();
        lin.version = (2, 0x10);
        lin.white_point = [0.95047, 1.0, 1.08905];
        let bytes = lin.with_encoded_bytes().to_bytes();
        assert_ne!(bytes, Builtin::LinearSrgb.profile().to_bytes());
        let mut d = Document::with_background("t", photocraft_doc::Size::new(8, 8), ColorMode::Rgb, SampleType::F32, Color::rgba(0.2, 0.6, 0.9, 1.0));
        d.icc_profile = Some(bytes.clone());
        let (_, r) = s.open_document(d, None);
        assert_eq!((r["action"].as_str(), r.get("ask")), (Some("kept"), None));
        assert_eq!(s.active().unwrap().doc.icc_profile.as_ref(), Some(&bytes));
        s.execute("edit.colorSettings", json!({"policyRgb": "preserve"})).unwrap();
        // Convert to working: pixels converted and the document tagged with sRGB.
        s.execute("edit.colorSettings", json!({"policyRgb": "convert"})).unwrap();
        let (_, r) = s.open_document(tagged("adobe-rgb-compat"), None);
        assert_eq!(r["action"], "converted");
        let d = &s.active().unwrap().doc;
        assert!(desc(d).unwrap().starts_with("sRGB"));
        assert!((d.layers[0].surface().unwrap().pixel(1, 1)[0] - 0.2).abs() > 0.01, "values changed by the conversion");
        // Off: the embedded profile is discarded.
        s.execute("edit.colorSettings", json!({"policyRgb": "off"})).unwrap();
        let (_, r) = s.open_document(tagged("display-p3"), None);
        assert_eq!(r["action"], "discarded");
        assert!(s.active().unwrap().doc.icc_profile.is_none());
        // Untagged files are assumed to be in a non-default working space and tagged with it.
        s.execute("edit.colorSettings", json!({"policyRgb": "preserve", "workingRgb": "display-p3"})).unwrap();
        let mut d = tagged("srgb");
        d.icc_profile = None;
        let (_, r) = s.open_document(d, None);
        assert_eq!(r["action"], "assigned");
        assert_eq!(desc(&s.active().unwrap().doc).as_deref(), Some("Display P3"));
    }

    /// Display P3 as an input profile with only an AToB table, like Apple's Wide Color Sharing
    /// Profile embedded in iPhone photos.
    fn input_only_p3() -> Profile {
        let p3 = Builtin::DisplayP3.profile();
        let t = Transform::new(p3, Builtin::LabD50.profile(), Intent::RelativeColorimetric, false).unwrap();
        let clut = craft_cms::Clut::sample(vec![9; 3], 3, |inp, out| t.eval(inp, out).unwrap()).unwrap();
        let ident = || craft_cms::pipeline::Stage::Curves(vec![craft_cms::Curve::Identity; 3]);
        let lut = craft_cms::profile::Lut {
            kind: craft_cms::profile::LutKind::Ab,
            inputs: 3,
            outputs: 3,
            stages: vec![ident(), craft_cms::pipeline::Stage::Clut(clut), ident()],
        };
        let mut p = p3.clone();
        p.class = craft_cms::ProfileClass::Input;
        p.pcs = craft_cms::Pcs::Lab;
        p.description = "Input-only P3".into();
        (p.matrix, p.trc) = (None, None);
        p.a2b = [Some(lut), None, None];
        p.b2a = [None, None, None];
        p.with_encoded_bytes()
    }

    #[test]
    fn input_only_profiles_are_converted_on_open() {
        // #3876: an iPhone photo's input-only profile was kept as the document's space, so
        // compositing anything into it failed with "RGB profile without matrix/TRC or BToA tags".
        let input = input_only_p3();
        assert!(Builtin::DisplayP3.profile().can_be_destination());
        assert!(!input.can_be_destination());
        let mut s = crate::session();
        let mut d = tagged("srgb");
        d.icc_profile = Some(input.to_bytes());
        let (photo, r) = s.open_document(d, None);
        assert_eq!((r["action"].as_str(), r["inputOnly"].as_bool(), r["ask"].as_bool()), (Some("converted"), Some(true), Some(true)));
        let doc = &s.active().unwrap().doc;
        assert!(desc(doc).unwrap().starts_with("sRGB"));
        // Converted from P3, not reinterpreted as sRGB.
        assert!((doc.layers[0].surface().unwrap().pixel(1, 1)[0] - 0.2).abs() > 0.01);
        let (other, _) = s.open_document(tagged("srgb"), None);
        s.execute("layer.copyToDocument", json!({"document": photo, "source": other})).unwrap();
        // Off still discards the profile, and profiles that can be a destination are still kept.
        s.execute("edit.colorSettings", json!({"policyRgb": "off"})).unwrap();
        let mut d = tagged("srgb");
        d.icc_profile = Some(input.to_bytes());
        let (_, r) = s.open_document(d, None);
        assert_eq!((r["action"].as_str(), r["inputOnly"].as_bool()), (Some("discarded"), Some(true)));
        s.execute("edit.colorSettings", json!({"policyRgb": "preserve"})).unwrap();
        let (_, r) = s.open_document(tagged("display-p3"), None);
        assert_eq!((r["action"].as_str(), r.get("inputOnly")), (Some("kept"), None));
    }

    /// A little-endian EXIF block whose Exif IFD holds ColorSpace = `space`.
    fn exif_color_space(space: u16) -> Vec<u8> {
        let mut b = b"Exif\0\0II\x2a\0\x08\0\0\0".to_vec();
        // IFD0: the Exif IFD pointer (LONG) to offset 26, then no next IFD.
        b.extend([1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
        // Exif IFD: ColorSpace (SHORT).
        b.extend([1, 0, 0x01, 0xA0, 3, 0, 1, 0, 0, 0]);
        b.extend(space.to_le_bytes());
        b.extend([0, 0, 0, 0, 0, 0]);
        b
    }

    fn untagged_camera_file(space: Option<u16>) -> Document {
        let mut d = tagged("srgb");
        d.icc_profile = None;
        d.metadata.exif = space.map(|v| Arc::new(exif_color_space(v)));
        d
    }

    /// The tag survives a real JPEG: written without an ICC profile, read back, opened as sRGB.
    #[test]
    fn exif_srgb_jpeg_round_trip() {
        let mut s = crate::session();
        s.execute("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
        // Embed Color Profile off: an untagged document is otherwise tagged sRGB on export (#9325).
        let mut opts = photocraft_io::ExportOptions::default();
        opts.encode.embed_icc = false;
        let r = photocraft_io::export(&untagged_camera_file(Some(1)), "x.jpg", &opts).unwrap();
        let back = photocraft_io::import("x.jpg", &r.bytes).unwrap().document;
        assert!(back.icc_profile.is_none(), "no ICC profile in the file");
        let (_, r) = s.open_document(back, None);
        assert_eq!((r["action"].as_str(), r["exif"].as_bool()), (Some("kept"), Some(true)));
        assert!(desc(&s.active().unwrap().doc).unwrap().starts_with("sRGB"));
    }

    /// #204: a camera file with no ICC profile but EXIF ColorSpace = sRGB opens as sRGB, as in
    /// Photoshop; Ignore EXIF Profile Tag opens it untagged (the working space).
    #[test]
    fn exif_srgb_tag_unless_ignored() {
        let mut s = crate::session();
        // Working sRGB: tagged sRGB, nothing to ask.
        let (_, r) = s.open_document(untagged_camera_file(Some(1)), None);
        assert_eq!((r["action"].as_str(), r["exif"].as_bool(), r.get("ask")), (Some("kept"), Some(true), None));
        assert!(desc(&s.active().unwrap().doc).unwrap().starts_with("sRGB"));
        // Working Display P3, Preserve: it stays sRGB instead of being read as P3.
        s.execute("edit.colorSettings", json!({"policyRgb": "preserve", "workingRgb": "display-p3"})).unwrap();
        let (_, r) = s.open_document(untagged_camera_file(Some(1)), None);
        assert_eq!((r["action"].as_str(), r["mismatch"].as_bool(), r["exif"].as_bool()), (Some("kept"), Some(true), Some(true)));
        assert!(desc(&s.active().unwrap().doc).unwrap().starts_with("sRGB"));
        // Convert: converted from sRGB to P3, so the pixel values change.
        s.execute("edit.colorSettings", json!({"policyRgb": "convert"})).unwrap();
        let (_, r) = s.open_document(untagged_camera_file(Some(1)), None);
        assert_eq!(r["action"], "converted");
        let d = &s.active().unwrap().doc;
        assert_eq!(desc(d).as_deref(), Some("Display P3"));
        assert!((d.layers[0].surface().unwrap().pixel(1, 1)[0] - 0.2).abs() > 0.01);
        // Uncalibrated, no EXIF, or Ignore EXIF Profile Tag on: untagged, so the working space.
        s.execute("edit.colorSettings", json!({"policyRgb": "preserve"})).unwrap();
        for (space, ignore) in [(Some(0xFFFF), false), (None, false), (Some(1), true)] {
            s.execute("prefs.set", json!({"path": "fileHandling.ignoreExifProfileTag", "value": ignore})).unwrap();
            let (_, r) = s.open_document(untagged_camera_file(space), None);
            assert_eq!((r["action"].as_str(), r.get("exif")), (Some("assigned"), None), "{space:?}, ignore {ignore}");
            assert_eq!(desc(&s.active().unwrap().doc).as_deref(), Some("Display P3"));
        }
        // An embedded profile always wins over the EXIF tag.
        s.execute("prefs.set", json!({"path": "fileHandling.ignoreExifProfileTag", "value": false})).unwrap();
        let mut d = tagged("adobe-rgb-compat");
        d.metadata.exif = Some(Arc::new(exif_color_space(1)));
        let (_, r) = s.open_document(d, None);
        assert_eq!((r["action"].as_str(), r.get("exif")), (Some("kept"), None));
        assert_eq!(desc(&s.active().unwrap().doc), Some(Builtin::from_id("adobe-rgb-compat").unwrap().profile().description.clone()));
    }

    #[test]
    fn mode_conversion_uses_working_spaces() {
        let mut s = crate::session();
        s.execute("edit.colorSettings", json!({"workingRgb": "rec2020"})).unwrap();
        for depth in [8, 16, 32] {
            s.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": depth})).unwrap();
            s.execute("image.mode.rgb", json!({})).unwrap();
            let d = &s.active().unwrap().doc;
            assert_eq!(d.mode, ColorMode::Rgb);
            assert!(desc(d).unwrap().contains("2020"), "depth {depth}: {:?}", desc(d));
        }
        // "working" specs follow the settings too.
        let p = s.color().resolve("working-rgb", None, None).unwrap();
        assert!(p.description.contains("2020"));
    }

    #[test]
    fn mismatch_resolution_command() {
        let mut s = crate::session();
        s.open_document(tagged("adobe-rgb-compat"), None);
        s.execute("color.profileMismatch", json!({"action": "convert"})).unwrap();
        assert!(desc(&s.active().unwrap().doc).unwrap().starts_with("sRGB"));
        s.undo();
        s.execute("color.profileMismatch", json!({"action": "discard"})).unwrap();
        assert!(s.active().unwrap().doc.icc_profile.is_none());
        assert!(s.execute("color.profileMismatch", json!({"action": "explode"})).is_err());
    }
}

#[cfg(test)]
#[path = "convert_gradient_tests.rs"]
mod convert_gradient_tests;

#[cfg(test)]
mod convert_profile_bitmap_tests;

#[cfg(test)]
mod convert_profile_adjustment_tests;

#[cfg(test)]
mod extract_channel_tests;

#[cfg(test)]
mod mode_grayscale_dither_tests;

#[cfg(test)]
mod gamut_own_profile_tests;
