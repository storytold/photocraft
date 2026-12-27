//! Camera Raw Filter › Save Settings… / Load Settings… (#4274): Adobe Camera Raw settings files
//! (`.xmp`), the `crs:` namespace (`http://ns.adobe.com/camera-raw-settings/1.0/`) on an
//! `x:xmpmeta/rdf:RDF/rdf:Description`, as attributes or as child elements.
//!
//! Loading applies only the settings the file holds, over the current ones, as Camera Raw's
//! Load Settings does; settings PhotoCraft has no control for (lens corrections, geometry,
//! defringe, …) are ignored and named in the report. The same reader fills the dialog from a
//! raw file's sidecar (`IMG_0001.xmp` beside `IMG_0001.CR2`), and the writer keeps it. Saving writes every supported
//! control, so loading the file in Photoshop reproduces the dialog.
//!
//! Blending is the exception (#28951): a file that holds split toning or Color Grading but no
//! `ColorGradeBlending` sets it too, to 100 for split toning alone and to 50 otherwise.
//!
//! White balance: a Camera Raw Filter on a rendered image uses the relative
//! `IncrementalTemperature` / `IncrementalTint` (−100..=100), which are PhotoCraft's Temperature
//! and Tint. The absolute `Temperature` (kelvin) / `Tint` of raw-file settings have no
//! counterpart and are ignored.
//!
//! Crop (#9985): `crs:HasCrop="True"` with `crs:CropTop` / `CropLeft` / `CropBottom` /
//! `CropRight`, fractions of the developed frame in the raw's stored orientation (before its
//! Orientation tag turns it upright), is read into [`LoadReport::crop`]; the raw open crops the
//! document with it ([`crate::raw::RawTuning::crop`]). The settings have no crop (Camera Raw
//! Filter has none). Without `HasCrop`, or with `HasCrop="False"`, the crop keys are stale and
//! mean nothing. A straightened crop (`CropAngle` other than 0) isn't applied.

use craft::imaging::raw::VignetteStyle;
pub use craft_crs::{CROP_KEYS, CRS_NS, Crop, MAX_XMP_BYTES};
use craft_crs::{CropState, Settings, Value, number, points, signed, toolkit};
use craft_metadata::{MergeRules, Metadata, XmpValue, merge_xmp};
use photocraft_algo::camera_raw::{CameraRaw, validate_curve};

type Field = fn(&mut CameraRaw) -> &mut f32;

/// `crs:` scalar name, PhotoCraft field, and the slider range values are clamped to.
const SCALARS: &[(&str, Field, f32, f32)] = &[
    ("IncrementalTemperature", |p| &mut p.temperature, -100.0, 100.0),
    ("IncrementalTint", |p| &mut p.tint, -100.0, 100.0),
    ("Exposure2012", |p| &mut p.exposure, -5.0, 5.0),
    ("Contrast2012", |p| &mut p.contrast, -100.0, 100.0),
    ("Highlights2012", |p| &mut p.highlights, -100.0, 100.0),
    ("Shadows2012", |p| &mut p.shadows, -100.0, 100.0),
    ("Whites2012", |p| &mut p.whites, -100.0, 100.0),
    ("Blacks2012", |p| &mut p.blacks, -100.0, 100.0),
    ("Texture", |p| &mut p.texture, -100.0, 100.0),
    ("Clarity2012", |p| &mut p.clarity, -100.0, 100.0),
    ("Dehaze", |p| &mut p.dehaze, -100.0, 100.0),
    ("Vibrance", |p| &mut p.vibrance, -100.0, 100.0),
    ("Saturation", |p| &mut p.saturation, -100.0, 100.0),
    ("ParametricShadows", |p| &mut p.curve_shadows, -100.0, 100.0),
    ("ParametricDarks", |p| &mut p.curve_darks, -100.0, 100.0),
    ("ParametricLights", |p| &mut p.curve_lights, -100.0, 100.0),
    ("ParametricHighlights", |p| &mut p.curve_highlights, -100.0, 100.0),
    ("ParametricShadowSplit", |p| &mut p.curve_splits[0], 0.0, 100.0),
    ("ParametricMidtoneSplit", |p| &mut p.curve_splits[1], 0.0, 100.0),
    ("ParametricHighlightSplit", |p| &mut p.curve_splits[2], 0.0, 100.0),
    ("HueAdjustmentRed", |p| &mut p.hsl_hue[0], -100.0, 100.0),
    ("HueAdjustmentOrange", |p| &mut p.hsl_hue[1], -100.0, 100.0),
    ("HueAdjustmentYellow", |p| &mut p.hsl_hue[2], -100.0, 100.0),
    ("HueAdjustmentGreen", |p| &mut p.hsl_hue[3], -100.0, 100.0),
    ("HueAdjustmentAqua", |p| &mut p.hsl_hue[4], -100.0, 100.0),
    ("HueAdjustmentBlue", |p| &mut p.hsl_hue[5], -100.0, 100.0),
    ("HueAdjustmentPurple", |p| &mut p.hsl_hue[6], -100.0, 100.0),
    ("HueAdjustmentMagenta", |p| &mut p.hsl_hue[7], -100.0, 100.0),
    ("SaturationAdjustmentRed", |p| &mut p.hsl_sat[0], -100.0, 100.0),
    ("SaturationAdjustmentOrange", |p| &mut p.hsl_sat[1], -100.0, 100.0),
    ("SaturationAdjustmentYellow", |p| &mut p.hsl_sat[2], -100.0, 100.0),
    ("SaturationAdjustmentGreen", |p| &mut p.hsl_sat[3], -100.0, 100.0),
    ("SaturationAdjustmentAqua", |p| &mut p.hsl_sat[4], -100.0, 100.0),
    ("SaturationAdjustmentBlue", |p| &mut p.hsl_sat[5], -100.0, 100.0),
    ("SaturationAdjustmentPurple", |p| &mut p.hsl_sat[6], -100.0, 100.0),
    ("SaturationAdjustmentMagenta", |p| &mut p.hsl_sat[7], -100.0, 100.0),
    ("LuminanceAdjustmentRed", |p| &mut p.hsl_lum[0], -100.0, 100.0),
    ("LuminanceAdjustmentOrange", |p| &mut p.hsl_lum[1], -100.0, 100.0),
    ("LuminanceAdjustmentYellow", |p| &mut p.hsl_lum[2], -100.0, 100.0),
    ("LuminanceAdjustmentGreen", |p| &mut p.hsl_lum[3], -100.0, 100.0),
    ("LuminanceAdjustmentAqua", |p| &mut p.hsl_lum[4], -100.0, 100.0),
    ("LuminanceAdjustmentBlue", |p| &mut p.hsl_lum[5], -100.0, 100.0),
    ("LuminanceAdjustmentPurple", |p| &mut p.hsl_lum[6], -100.0, 100.0),
    ("LuminanceAdjustmentMagenta", |p| &mut p.hsl_lum[7], -100.0, 100.0),
    // Color Grading keeps the split-toning names for the shadow and highlight wheels' hue and
    // saturation, and the balance.
    ("SplitToningShadowHue", |p| &mut p.grade_shadows.hue, 0.0, 360.0),
    ("SplitToningShadowSaturation", |p| &mut p.grade_shadows.sat, 0.0, 100.0),
    ("ColorGradeShadowLum", |p| &mut p.grade_shadows.lum, -100.0, 100.0),
    ("ColorGradeMidtoneHue", |p| &mut p.grade_midtones.hue, 0.0, 360.0),
    ("ColorGradeMidtoneSat", |p| &mut p.grade_midtones.sat, 0.0, 100.0),
    ("ColorGradeMidtoneLum", |p| &mut p.grade_midtones.lum, -100.0, 100.0),
    ("SplitToningHighlightHue", |p| &mut p.grade_highlights.hue, 0.0, 360.0),
    ("SplitToningHighlightSaturation", |p| &mut p.grade_highlights.sat, 0.0, 100.0),
    ("ColorGradeHighlightLum", |p| &mut p.grade_highlights.lum, -100.0, 100.0),
    ("ColorGradeGlobalHue", |p| &mut p.grade_global.hue, 0.0, 360.0),
    ("ColorGradeGlobalSat", |p| &mut p.grade_global.sat, 0.0, 100.0),
    ("ColorGradeGlobalLum", |p| &mut p.grade_global.lum, -100.0, 100.0),
    ("ColorGradeBlending", |p| &mut p.grade_blending, 0.0, 100.0),
    ("SplitToningBalance", |p| &mut p.grade_balance, -100.0, 100.0),
    ("Sharpness", |p| &mut p.sharpen_amount, 0.0, 150.0),
    ("SharpenRadius", |p| &mut p.sharpen_radius, 0.5, 3.0),
    ("SharpenDetail", |p| &mut p.sharpen_detail, 0.0, 100.0),
    ("SharpenEdgeMasking", |p| &mut p.sharpen_masking, 0.0, 100.0),
    ("LuminanceSmoothing", |p| &mut p.noise_luminance, 0.0, 100.0),
    ("LuminanceNoiseReductionDetail", |p| &mut p.noise_luminance_detail, 0.0, 100.0),
    ("ColorNoiseReduction", |p| &mut p.noise_color, 0.0, 100.0),
    ("ColorNoiseReductionDetail", |p| &mut p.noise_color_detail, 0.0, 100.0),
    ("GrainAmount", |p| &mut p.grain_amount, 0.0, 100.0),
    ("GrainSize", |p| &mut p.grain_size, 0.0, 100.0),
    ("GrainFrequency", |p| &mut p.grain_roughness, 0.0, 100.0),
    ("PostCropVignetteAmount", |p| &mut p.vignette_amount, -100.0, 100.0),
    ("PostCropVignetteMidpoint", |p| &mut p.vignette_midpoint, 0.0, 100.0),
    ("PostCropVignetteRoundness", |p| &mut p.vignette_roundness, -100.0, 100.0),
    ("PostCropVignetteFeather", |p| &mut p.vignette_feather, 0.0, 100.0),
    ("PostCropVignetteHighlightContrast", |p| &mut p.vignette_highlights, 0.0, 100.0),
    // Calibration
    ("ShadowTint", |p| &mut p.shadow_tint, -100.0, 100.0),
    ("RedHue", |p| &mut p.calibration_hue[0], -100.0, 100.0),
    ("RedSaturation", |p| &mut p.calibration_sat[0], -100.0, 100.0),
    ("GreenHue", |p| &mut p.calibration_hue[1], -100.0, 100.0),
    ("GreenSaturation", |p| &mut p.calibration_sat[1], -100.0, 100.0),
    ("BlueHue", |p| &mut p.calibration_hue[2], -100.0, 100.0),
    ("BlueSaturation", |p| &mut p.calibration_sat[2], -100.0, 100.0),
];

type Curve = fn(&mut CameraRaw) -> &mut Vec<[f32; 2]>;
const CURVES: &[(&str, Curve)] = &[
    ("ToneCurvePV2012", |p| &mut p.point_curve),
    ("ToneCurvePV2012Red", |p| &mut p.point_curve_red),
    ("ToneCurvePV2012Green", |p| &mut p.point_curve_green),
    ("ToneCurvePV2012Blue", |p| &mut p.point_curve_blue),
];

const STYLES: &[(&str, VignetteStyle)] = &[("1", VignetteStyle::HighlightPriority), ("2", VignetteStyle::ColorPriority), ("3", VignetteStyle::PaintOverlay)];

/// Bookkeeping fields Camera Raw writes that carry no setting.
const METADATA: &[&str] = &[
    "Version",
    "ProcessVersion",
    "HasSettings",
    "WhiteBalance",
    "ToneCurveName2012",
    "CameraProfile",
    "PresetType",
    "UUID",
    "SupportsAmount",
    "SupportsColor",
    "SupportsMonochrome",
    "SupportsHighDynamicRange",
    "SupportsNormalDynamicRange",
    "SupportsSceneReferred",
    "SupportsOutputReferred",
    "CameraModelRestriction",
    "Copyright",
    "ContactInfo",
    "Name",
    "ShortName",
    "SortName",
    "Group",
    "Description",
    // The raw file the sidecar belongs to (Lightroom and Camera Raw name it).
    "RawFileName",
];

/// What [`load`] applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadReport {
    /// How many settings were applied (a crop counts as one).
    pub applied: usize,
    /// `crs:` settings without a PhotoCraft control (set to something other than their neutral
    /// value), or with an unusable value, in file order; then the keys of a crop that isn't
    /// applied (straightened, unreadable or empty).
    pub ignored: Vec<String>,
    /// The file's crop, when it has one that isn't the whole frame. The settings hold no crop,
    /// so the caller applies it (a raw open crops the document) or reports it.
    pub crop: Option<Crop>,
    /// The photo's rating and colour label a sidecar carries beside the settings.
    pub marks: Marks,
}

/// The `xmp:Rating` of a rejected photo (Adobe XMP Specification, XMP basic namespace: -1 is "rejected", 0 "unrated").
pub const REJECTED: i8 = -1;

/// A photo's star rating (`xmp:Rating`) and colour label (`xmp:Label`), which a raw file's
/// sidecar carries beside its settings (RAW Develop's Done writes them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The stars, 0 to 5, or [`REJECTED`]: `xmp:Rating` is one value, so a reject takes the place of the stars.
    pub rating: i8,
    /// The label's name as written (`Select`, `Second`, …).
    pub label: Option<String>,
}

impl Marks {
    /// No rating, no reject and no label.
    pub fn is_empty(&self) -> bool {
        self.rating == 0 && self.label.is_none()
    }
}

/// `"0, 0"` items of an `rdf:Seq` → curve points.
fn curve(items: &[String]) -> Option<Vec<[f32; 2]>> {
    let mut pts = points(items)?;
    validate_curve(&pts).ok()?;
    // Camera Raw's linear curve is the identity's two end points; PhotoCraft's is empty.
    if pts == [[0.0, 0.0], [255.0, 255.0]] {
        pts.clear();
    }
    Some(pts)
}

/// An unsupported setting at its neutral value changes nothing, so it isn't reported: zero,
/// `False`, and the few neutral values that aren't zero.
fn neutral(name: &str, value: &str) -> bool {
    let v = value.trim();
    // Neutral at this value alone: 0 changes the picture here (#28641, #28623).
    match name {
        "ColorNoiseReductionSmoothness" => return number(v) == Some(50.0),
        "CurveRefineSaturation" => return number(v) == Some(100.0),
        _ => {}
    }
    if v.eq_ignore_ascii_case("false") || number(v) == Some(0.0) {
        return true;
    }
    match name {
        "GrainSeed" => true,
        "VignetteMidpoint" => number(v) == Some(50.0),
        "PerspectiveScale" => number(v) == Some(100.0),
        _ => name.starts_with("Defringe") && name.contains("Hue"),
    }
}

/// The parts of Glow, which do nothing while Glow itself is off (#28641).
const GLOW_PARTS: [&str; 6] = ["GlowRange", "GlowSpread", "GlowWarmth", "GlowStyle", "GlowDirection", "GlowSoftness"];

/// Leaves out of `report` the unsupported parts of a setting that is off, which change nothing
/// whatever their number: Glow's while Glow is 0 or absent, and the Color noise reduction's
/// Smoothness while that is 0 (#28641). A part whose value isn't a number stays named, as the
/// file is damaged there.
fn drop_idle_parts(report: &mut LoadReport, settings: &Settings, params: &CameraRaw) {
    let glow = settings.entries.iter().find(|(name, _)| name.as_str() == "Glow");
    let glow_off = glow.is_none_or(|(_, value)| matches!(value, Value::Text(t) if number(t) == Some(0.0)));
    let color_noise_off = params.noise_color == 0.0;
    let unreadable = |name: &str| settings.entries.iter().any(|(n, value)| n.as_str() == name && !matches!(value, Value::Text(t) if number(t).is_some()));
    report.ignored.retain(|name| {
        let idle = match name.as_str() {
            "ColorNoiseReductionSmoothness" => color_noise_off,
            part => glow_off && GLOW_PARTS.contains(&part),
        };
        !idle || unreadable(name)
    });
}

fn apply_text(params: &mut CameraRaw, report: &mut LoadReport, name: &str, value: &str) {
    if name == "HasCrop" || CROP_KEYS.contains(&name) {
        return;
    }
    if let Some((_, field, lo, hi)) = SCALARS.iter().find(|(n, ..)| *n == name) {
        match number(value) {
            Some(v) => {
                *field(params) = v.clamp(*lo, *hi);
                report.applied += 1;
            }
            None => report.ignored.push(name.to_string()),
        }
    } else if name == "PostCropVignetteStyle" {
        match STYLES.iter().find(|(n, _)| *n == value.trim()) {
            Some((_, style)) => {
                params.vignette_style = *style;
                report.applied += 1;
            }
            None => report.ignored.push(name.to_string()),
        }
    } else if !METADATA.contains(&name) && !neutral(name, value) {
        report.ignored.push(name.to_string());
    }
}

/// [`load`], or `None` for XMP that holds no Camera Raw setting, rating or label, as another
/// program's sidecar may: that is not an error where a sidecar is looked for, not chosen.
pub fn load_if_any(params: &mut CameraRaw, bytes: &[u8]) -> Result<Option<LoadReport>, String> {
    match Settings::parse(bytes) {
        Err(craft_crs::Error::NoSettings) => Ok(None),
        _ => load(params, bytes).map(Some),
    }
}

/// Apply a Camera Raw settings file over `params`. Fails on input that isn't XMP or holds no
/// Camera Raw settings; never panics on malformed input.
pub fn load(params: &mut CameraRaw, bytes: &[u8]) -> Result<LoadReport, String> {
    let settings = Settings::parse(bytes).map_err(|e| e.to_string())?;
    let mut next = params.clone();
    let mut report = LoadReport::default();
    for (name, val) in &settings.entries {
        if let Some((_, field)) = CURVES.iter().find(|(n, _)| *n == name.as_str()) {
            match val {
                Value::Seq(items) => match curve(items) {
                    Some(pts) => {
                        *field(&mut next) = pts;
                        report.applied += 1;
                    }
                    None => report.ignored.push(name.clone()),
                },
                _ => report.ignored.push(name.clone()),
            }
        } else {
            match val {
                Value::Text(t) => apply_text(&mut next, &mut report, name, t),
                Value::Seq(_) | Value::Structured(_) => {
                    if !METADATA.contains(&name.as_str()) {
                        report.ignored.push(name.clone());
                    }
                }
            }
        }
    }
    // A file with no Blending of its own: split toning from before Color Grading had both wheels blend fully (100);
    // one that holds any Color Grading field means the default 50.
    let holds = |prefix: &str| settings.entries.iter().any(|(name, _)| name.starts_with(prefix));
    if !holds("ColorGradeBlending") {
        if holds("ColorGrade") {
            next.grade_blending = 50.0;
        } else if holds("SplitToning") {
            next.grade_blending = 100.0;
        }
    }
    drop_idle_parts(&mut report, &settings, &next);
    report.marks = Marks { rating: settings.rating.unwrap_or(0), label: settings.label.clone() };
    match settings.crop() {
        CropState::None => {}
        CropState::Crop(c) => {
            report.crop = Some(c);
            report.applied += 1;
        }
        CropState::Unusable(keys) => {
            report.ignored.extend(keys.into_iter().map(str::to_string));
        }
    }
    *params = next;
    Ok(report)
}

/// Holds settings that did not come through [`load`] (a record the app kept of unsaved edits, not a sidecar) to
/// what [`load`] gives: each scalar is clamped to its slider range, as a sidecar's is. Fails, with `params` as they
/// were, on a scalar that is not a finite number or a point curve [`load`] would not apply.
pub fn conform(params: &mut CameraRaw) -> Result<(), String> {
    let mut next = params.clone();
    for (name, field, lo, hi) in SCALARS {
        let value = field(&mut next);
        if !value.is_finite() {
            return Err(format!("{name} is not a number"));
        }
        *value = value.clamp(*lo, *hi);
    }
    for (name, field) in CURVES {
        validate_curve(field(&mut next)).map_err(|e| format!("{name}: {e}"))?;
    }
    *params = next;
    Ok(())
}

/// The XMP toolkit [`save`] names on `x:xmpmeta`.
const TOOLKIT: &str = "PhotoCraft";

/// Did [`save`] write this file? True when its `x:xmpmeta` names PhotoCraft as the toolkit
/// (`x:xmptk`). Lightroom, Bridge and Camera Raw put their own toolkit there when they write a
/// file, so a sidecar another application touched since reads false. Never panics.
pub fn is_photocraft_xmp(bytes: &[u8]) -> bool {
    toolkit(bytes).as_deref() == Some(TOOLKIT)
}

/// Write `params` as a Camera Raw settings file Photoshop's Load Settings… reads.
pub fn save(params: &CameraRaw) -> String {
    save_with_crop(params, None)
}

/// [`save`] with a raw file's crop, so rewriting a sidecar keeps the crop it was opened with.
pub fn save_with_crop(params: &CameraRaw, crop: Option<Crop>) -> String {
    save_sidecar(params, crop, &Marks::default())
}

/// [`save_with_crop`] with the photo's rating and label: a raw file's sidecar as RAW Develop's
/// Done writes it. A rating of 0 and no label write neither; a reject is written as -1.
pub fn save_sidecar(params: &CameraRaw, crop: Option<Crop>, marks: &Marks) -> String {
    let mut settings = settings_of(params);
    settings.rating = (marks.rating != 0).then(|| marks.rating.clamp(REJECTED, 5));
    settings.label = marks.label.clone().filter(|label| !label.trim().is_empty());
    if let Some(c) = crop {
        settings.set_crop(c);
    }
    settings.to_xmp(TOOLKIT)
}

/// The `crs:` settings [`save`] writes for `params`.
fn settings_of(params: &CameraRaw) -> Settings {
    let mut p = params.clone();
    let wb = if p.temperature != 0.0 || p.tint != 0.0 { "Custom" } else { "As Shot" };
    let mut settings = Settings::default();
    settings.set("Version", "18.4");
    settings.set("ProcessVersion", "15.4");
    settings.set("WhiteBalance", wb);
    for (name, field, lo, _) in SCALARS {
        let v = *field(&mut p);
        let text = match *name {
            "Exposure2012" => signed(v, 2),
            "SharpenRadius" => signed(v, 1),
            _ if *lo < 0.0 => signed(v.round(), 0),
            _ => format!("{:.0}", v.round()),
        };
        settings.set(name, text);
    }
    let style = STYLES.iter().find(|(_, s)| *s == p.vignette_style).map_or("1", |(n, _)| n);
    settings.set("PostCropVignetteStyle", style);
    settings.set("ToneCurveName2012", "Custom");
    settings.set("HasSettings", "True");
    for (name, field) in CURVES {
        let pts = field(&mut p);
        let pts = if pts.is_empty() { vec![[0.0, 0.0], [255.0, 255.0]] } else { pts.clone() };
        let items = pts.into_iter().map(|[x, y]| format!("{}, {}", x.round(), y.round())).collect();
        settings.set_seq(name, items);
    }
    settings
}

/// An existing sidecar with the user's changes written into it, whichever application made it.
/// Everything else is kept, and with nothing to change the bytes come back as they were.
///
/// A setting is written when `params` differs from what the file holds and, given `opened` (the
/// settings the edit started from), from that too, so one the user didn't touch keeps the file's
/// value. `rating` ([`Marks::rating`]) and `label` are `Some` when the user changed them. The crop is never touched.
///
/// `seen` is what the sidecar held when the photo was opened (`None`: there was none). A property
/// that would be written or removed, including those an edit brings with it, but no longer holds
/// what it held then was changed by someone else: unless it already holds what would be written,
/// that is an error naming it, not an overwrite. Also fails on a file that can't be read as XMP.
pub fn merge_sidecar(
    existing: &[u8],
    seen: Option<&[u8]>,
    opened: Option<&CameraRaw>,
    params: &CameraRaw,
    rating: Option<i8>,
    label: Option<Option<&str>>,
) -> Result<Vec<u8>, String> {
    merge_changes(existing, seen, opened, params, rating, label, true)
}

/// `seen`, what the sidecar held when the photo was opened, with the user's changes in it where the file was found to
/// hold them already: nothing was written, so it gets none of the marks (`HasSettings`, versions) an edit brings along.
pub fn note_held(seen: &[u8], opened: Option<&CameraRaw>, params: &CameraRaw, rating: Option<i8>, label: Option<Option<&str>>) -> Result<Vec<u8>, String> {
    merge_changes(seen, Some(seen), opened, params, rating, label, false)
}

fn merge_changes(
    existing: &[u8],
    seen: Option<&[u8]>,
    opened: Option<&CameraRaw>,
    params: &CameraRaw,
    rating: Option<i8>,
    label: Option<Option<&str>>,
    marks: bool,
) -> Result<Vec<u8>, String> {
    if opened == Some(params) && rating.is_none() && label.is_none() {
        return Ok(existing.to_vec());
    }
    let mut out = std::str::from_utf8(existing).map_err(|_| "not UTF-8 text".to_string())?.to_string();
    let have = match Settings::parse(existing) {
        Ok(settings) => settings,
        Err(craft_crs::Error::NoSettings) => Settings::default(),
        Err(error) => return Err(error.to_string()),
    };
    let mut disk = CameraRaw::default();
    if !have.entries.is_empty() {
        load(&mut disk, existing)?;
    }
    let before = seen.and_then(|seen| Settings::parse(seen).ok()).unwrap_or_default();
    // A file that never had develop settings has none to keep: an edit writes all that isn't a default. Where they were
    // removed since the photo was opened, only what the user changed is written.
    let base = opened.filter(|opened| !(have.entries.is_empty() && before.entries.is_empty()) || *opened == params).map(settings_of);
    let was = settings_of(&disk);
    let full = settings_of(params).entries;
    let mut changed = full.clone();
    changed.retain(|name, value| was.entries.get(name) != Some(&*value) && base.as_ref().is_none_or(|base| base.entries.get(name) != Some(&*value)));
    // A move too small for the whole numbers the file holds (0.4 to 0) is the user's change as well.
    if let Some(opened) = opened {
        let (mut from, mut to) = (opened.clone(), params.clone());
        for (name, field, _, _) in SCALARS {
            if *field(&mut from) != *field(&mut to)
                && let Some(value @ Value::Text(text)) = full.get(*name)
                && have.text(name).and_then(number) != number(text)
            {
                changed.insert((*name).to_string(), value.clone());
            }
        }
        for (name, field) in CURVES {
            if *field(&mut from) != *field(&mut to)
                && let Some(value) = full.get(*name)
                && !same_value(name, have.get(name), Some(value))
            {
                changed.insert((*name).to_string(), value.clone());
            }
        }
    }
    let rating = rating.map(|stars| stars.clamp(REJECTED, 5)).filter(|stars| have.rating.unwrap_or(0) != *stars);
    let label = label.map(|label| label.map(str::trim).filter(|label| !label.is_empty())).filter(|label| *label != have.label.as_deref());
    // The plain defaults chosen over other starting settings (Auto's) leave no value to write: the file still has to say
    // that it has settings, or the photo would start with those others again.
    let defaults_chosen = have.entries.is_empty() && before.entries.is_empty() && opened.is_some_and(|opened| opened != params);
    if marks && (!changed.is_empty() || defaults_chosen) {
        let curve = changed.keys().any(|name| name.starts_with("ToneCurvePV2012"));
        for (name, needed) in [
            ("ToneCurveName2012", curve),
            ("HasSettings", have.text("HasSettings") != Some("True")),
            ("Version", have.get("Version").is_none()),
            ("ProcessVersion", have.get("ProcessVersion").is_none()),
        ] {
            if needed && let Some(value) = full.get(name) {
                changed.insert(name.to_string(), value.clone());
            }
        }
    }
    // Checked once everything that will be written is known.
    let was_changed = |name: &str, value: &Value| {
        let now = have.get(name);
        !same_value(name, now, before.get(name)) && !same_value(name, now, Some(value))
    };
    let mut theirs: Vec<&str> = changed.iter().filter(|(name, value)| was_changed(name, value)).map(|(name, _)| name.as_str()).collect();
    if rating.is_some() && have.rating != before.rating {
        theirs.push("Rating");
    }
    if label.is_some() && have.label != before.label {
        theirs.push("Label");
    }
    if !theirs.is_empty() {
        return Err(format!("another program changed {} since the photo was opened", theirs.join(", ")));
    }
    if !changed.is_empty() {
        let owned: Vec<String> = changed.keys().map(|name| format!("crs:{name}")).collect();
        // The merge copies elements, so text settings are written as elements, not attributes.
        let as_element = |(name, value): (String, Value)| match value {
            Value::Text(text) => (name, Value::Structured(XmpValue::Text(text))),
            other => (name, other),
        };
        let fresh = Settings { entries: changed.into_iter().map(as_element).collect(), ..Settings::default() };
        out = merge(&out, &fresh.to_xmp(TOOLKIT), &owned)?;
    }
    let mut owned = Vec::new();
    if rating.is_some() {
        owned.push("xmp:Rating".to_string());
    }
    if label.is_some() {
        owned.push("xmp:Label".to_string());
    }
    if !owned.is_empty() {
        let fresh = craft_metadata::write_xmp(&Metadata {
            rating: rating.filter(|stars| *stars != 0),
            label: label.flatten().map(str::to_string),
            ..Metadata::default()
        });
        out = merge(&out, &fresh, &owned)?;
    }
    Ok(out.into_bytes())
}

/// Whether two values of the setting `name` are one: a slider's number and a curve's points in any digits (`+0.4` and
/// `+0.40`), everything else as it is written.
fn same_value(name: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Some(Value::Text(a)), Some(Value::Text(b))) if SCALARS.iter().any(|(scalar, ..)| *scalar == name) => {
            number(a).zip(number(b)).is_some_and(|(a, b)| a == b)
        }
        (Some(Value::Seq(a)), Some(Value::Seq(b))) if CURVES.iter().any(|(curve, _)| *curve == name) => points(a).zip(points(b)).is_some_and(|(a, b)| a == b),
        _ => false,
    }
}

/// `existing` with the `owned` properties replaced by those `fresh` states.
fn merge(existing: &str, fresh: &str, owned: &[String]) -> Result<String, String> {
    let owned: Vec<&str> = owned.iter().map(String::as_str).collect();
    merge_xmp(existing, fresh, MergeRules { owned: &owned, ..MergeRules::default() }).map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "camera_raw_xmp_neutral_tests.rs"]
mod camera_raw_xmp_neutral_tests;

#[cfg(test)]
#[path = "camera_raw_refine_saturation_tests.rs"]
mod camera_raw_refine_saturation_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// `CameraRaw` with the named fields set (the type is `#[non_exhaustive]`, so no struct expression), or a copy of a base with them set.
    macro_rules! cr {
        ($($f:ident : $v:expr),* $(,)?) => {{
            let mut s = CameraRaw::default();
            $(s.$f = $v;)*
            s
        }};
        ($base:expr => $($f:ident : $v:expr),* $(,)?) => {{
            let mut s: CameraRaw = $base;
            $(s.$f = $v;)*
            s
        }};
    }

    /// A hand-written settings file laid out as Photoshop 26's Camera Raw Filter saves one (the
    /// field set and order follow Camera Raw 18; the values are synthetic), plus element-form
    /// settings, which XMP allows and some writers use.
    const FIXTURE: &[u8] = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000 1.000000, 0000/00/00-00:00:00        ">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   crs:Version="18.1.1" crs:ProcessVersion="15.4" crs:WhiteBalance="Custom"
   crs:IncrementalTemperature="0" crs:IncrementalTint="+10" crs:Exposure2012="+0.05"
   crs:Contrast2012="-5" crs:Highlights2012="-20" crs:Shadows2012="+10" crs:Whites2012="+35"
   crs:Blacks2012="0" crs:Texture="+30" crs:Clarity2012="+5" crs:Vibrance="+20" crs:Saturation="-5"
   crs:ParametricShadowSplit="25" crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="75"
   crs:Sharpness="15" crs:SharpenRadius="+1.0" crs:LuminanceSmoothing="5"
   crs:LuminanceNoiseReductionContrast="0" crs:HueAdjustmentGreen="+25" crs:SaturationAdjustmentGreen="+20"
   crs:ColorGradeBlending="50" crs:LensProfileEnable="0" crs:VignetteAmount="-20"
   crs:PerspectiveScale="100" crs:GrainAmount="10" crs:RedHue="-5" crs:GrainSeed="2834497962"
   crs:ToneCurveName2012="Linear" crs:CameraProfile="Default Color" crs:HasSettings="True" crs:HasCrop="False">
   <crs:Dehaze>+12</crs:Dehaze>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
   <crs:ToneCurvePV2012Red>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>128, 140</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012Red>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn reads_a_photoshop_preset() {
        let mut p = CameraRaw::default();
        let r = load(&mut p, FIXTURE).unwrap();
        assert_eq!(p.tint, 10.0);
        assert_eq!(p.exposure, 0.05);
        assert_eq!((p.contrast, p.highlights, p.shadows, p.whites), (-5.0, -20.0, 10.0, 35.0));
        assert_eq!((p.texture, p.clarity, p.vibrance, p.saturation), (30.0, 5.0, 20.0, -5.0));
        assert_eq!((p.hsl_hue[3], p.hsl_sat[3]), (25.0, 20.0));
        assert_eq!((p.sharpen_amount, p.noise_luminance, p.grain_amount), (15.0, 5.0, 10.0));
        assert_eq!(p.grade_blending, 50.0);
        // The linear tone curve is PhotoCraft's empty one; an element-form setting is read too.
        assert!(p.point_curve.is_empty());
        assert_eq!(p.point_curve_red, vec![[0.0, 0.0], [128.0, 140.0], [255.0, 255.0]]);
        assert_eq!(p.dehaze, 12.0);
        // Lens vignetting, calibration and geometry have no counterpart.
        assert_eq!(r.ignored, vec!["VignetteAmount".to_string()], "the Calibration panel's keys load now");
        assert_eq!(p.calibration_hue[0], -5.0);
    }

    /// A settings file nested 20 000 deep overflowed the XML parser's recursion (an abort nothing
    /// can catch); it is an error now. The small stack makes a regression abort instead of passing.
    #[test]
    fn deeply_nested_settings_are_an_error_not_a_stack_overflow() {
        let xml = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">{}{}</x:xmpmeta>", "<a>".repeat(20_000), "</a>".repeat(20_000));
        let e =
            std::thread::Builder::new().stack_size(512 * 1024).spawn(move || load(&mut CameraRaw::default(), xml.as_bytes()).err()).unwrap().join().unwrap();
        assert!(e.as_deref().is_some_and(|m| m.contains("nested")), "{e:?}");
    }

    #[test]
    fn save_then_load_round_trips() {
        let mut p = cr! {
        temperature: -12.0,
        exposure: 1.25,
        contrast: 30.0,
        sharpen_radius: 1.4,
        vignette_amount: -40.0,
        vignette_style: VignetteStyle::PaintOverlay,
        curve_splits: [20.0, 45.0, 80.0],
        point_curve: vec![[0.0, 10.0], [128.0, 150.0], [255.0, 240.0]]};
        p.hsl_lum[5] = -33.0;
        p.grade_shadows.hue = 210.0;
        p.grade_shadows.sat = 40.0;
        p.grade_global.lum = 7.0;
        let text = save(&p);
        assert!(text.contains("crs:Exposure2012=\"+1.25\""));
        assert!(text.contains("crs:WhiteBalance=\"Custom\""));
        let mut back = CameraRaw::default();
        let r = load(&mut back, text.as_bytes()).unwrap();
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        assert_eq!(back, p);
    }

    #[test]
    fn load_applies_only_the_settings_in_the_file() {
        let mut p = cr! { contrast: 40.0};
        let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"><crs:Exposure2012>-9</crs:Exposure2012>
            <crs:Clarity2012>abc</crs:Clarity2012></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let r = load(&mut p, xmp).unwrap();
        assert_eq!((p.exposure, p.contrast, p.clarity), (-5.0, 40.0, 0.0));
        assert_eq!(r, LoadReport { applied: 1, ignored: vec!["Clarity2012".into()], crop: None, marks: Marks::default() });
    }

    #[test]
    fn conform_gives_what_a_sidecar_with_the_same_values_loads_as() {
        // In range: nothing changes.
        let fine = cr! { exposure: 0.5, sharpen_radius: 1.2, point_curve: vec![[0.0, 0.0], [128.0, 140.0], [255.0, 255.0]]};
        let mut p = fine.clone();
        conform(&mut p).unwrap();
        assert_eq!(p, fine);
        // Out of range: the slider's limit, as `load` clamps a sidecar's value.
        let mut p = cr! { exposure: -9.0, contrast: 400.0, sharpen_radius: 0.0, curve_splits: [-1.0, 50.0, 101.0]};
        conform(&mut p).unwrap();
        assert_eq!((p.exposure, p.contrast, p.sharpen_radius, p.curve_splits), (-5.0, 100.0, 0.5, [0.0, 50.0, 100.0]));
        // Not a number, or a curve `load` would not apply: refused, and nothing is changed.
        for bad in [
            cr! { contrast: 400.0, exposure: f32::NAN},
            cr! { contrast: 400.0, hsl_lum: [0.0, 0.0, 0.0, f32::INFINITY, 0.0, 0.0, 0.0, 0.0]},
            cr! { contrast: 400.0, point_curve_red: vec![[10.0, 10.0]]},
            cr! { contrast: 400.0, point_curve: vec![[0.0, 0.0], [300.0, 255.0]]},
            cr! { contrast: 400.0, point_curve_blue: vec![[0.0, 0.0], [f32::NAN, 255.0]]},
        ] {
            let mut p = bad.clone();
            assert!(conform(&mut p).is_err(), "{bad:?}");
            assert_eq!(p.contrast, 400.0);
        }
    }

    #[test]
    fn malformed_input_is_an_error_and_leaves_settings_alone() {
        let before = cr! { exposure: 0.5};
        for bad in [
            &b""[..],
            b"\xff\xfe\x00garbage",
            b"<x:xmpmeta><unclosed",
            b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>",
            b"<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY e \"x\">]><a>&e;</a>",
        ] {
            let mut p = before.clone();
            assert!(load(&mut p, bad).is_err());
            assert_eq!(p, before);
        }
        // A broken curve or NaN is skipped, not fatal.
        let xmp = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description
            xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Contrast2012="NaN"><crs:ToneCurvePV2012><rdf:Seq>
            <rdf:li>10</rdf:li></rdf:Seq></crs:ToneCurvePV2012></rdf:Description></rdf:RDF>"#;
        let mut p = before.clone();
        let r = load(&mut p, xmp).unwrap();
        assert_eq!(p, before);
        assert_eq!(r.ignored, vec!["Contrast2012".to_string(), "ToneCurvePV2012".to_string()]);
    }

    #[test]
    fn is_photocraft_xmp_reads_the_toolkit_marker() {
        let own = save(&cr! { contrast: 15.0});
        assert!(is_photocraft_xmp(own.as_bytes()));
        let wrapped = format!("\u{feff}<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{own}<?xpacket end=\"w\"?>");
        assert!(is_photocraft_xmp(wrapped.as_bytes()), "an xpacket wrapper and a byte order mark");
        assert!(!is_photocraft_xmp(FIXTURE), "Camera Raw's own toolkit");
        for other in [
            &b""[..],
            b"<x:xmpmeta",
            b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>",
            b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" xmptk=\"PhotoCraft\"/>",
            b"<x:xmpmeta xmlns:x=\"other:ns/\" x:xmptk=\"PhotoCraft\"/>",
            b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"PhotoCraft 2\"/>",
            b"\xff\xfe",
        ] {
            assert!(!is_photocraft_xmp(other), "{}", String::from_utf8_lossy(other));
        }
    }

    /// A settings file with the `crs:` attributes `attrs`.
    fn with(attrs: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:crs=\"{CRS_NS}\" crs:RawFileName=\"IMG_0004.CR2\" {attrs}/></rdf:RDF></x:xmpmeta>"
        )
    }

    fn report(attrs: &str) -> LoadReport {
        load(&mut CameraRaw::default(), with(attrs).as_bytes()).unwrap()
    }

    /// #9985: Lightroom's sidecar named the crop's bottom and right edges and the raw's file name
    /// as unsupported; the crop is read now, and the file name is bookkeeping.
    #[test]
    fn reads_the_crop_and_not_the_file_name() {
        let r = report(r#"crs:HasCrop="True" crs:CropTop="0.1" crs:CropLeft="0.2" crs:CropBottom="0.9" crs:CropRight="0.75" crs:CropAngle="0""#);
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        assert_eq!(r.crop, Some(Crop { top: 0.1, left: 0.2, bottom: 0.9, right: 0.75 }));
        assert_eq!(r.applied, 1);
        // Element form, and the keys spread over two descriptions, read the same.
        let xmp = format!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:crs=\"{CRS_NS}\"><crs:HasCrop>True</crs:HasCrop><crs:CropBottom>0.5</crs:CropBottom></rdf:Description><rdf:Description xmlns:crs=\"{CRS_NS}\" crs:CropRight=\"0.5\"/></rdf:RDF>"
        );
        let r = load(&mut CameraRaw::default(), xmp.as_bytes()).unwrap();
        assert_eq!(r.crop, Some(Crop { top: 0.0, left: 0.0, bottom: 0.5, right: 0.5 }), "missing edges are the frame's");
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
    }

    #[test]
    fn no_crop_without_has_crop_true() {
        let keys = r#"crs:CropTop="0.1" crs:CropLeft="0.2" crs:CropBottom="0.9" crs:CropRight="0.75" crs:CropAngle="3""#;
        for has in ["", r#"crs:HasCrop="False""#, r#"crs:HasCrop="false""#] {
            let r = report(&format!("{has} {keys}"));
            assert_eq!((r.crop, r.ignored.clone(), r.applied), (None, Vec::new(), 0), "{has:?}: {r:?}");
        }
        // The whole frame is no crop, and nothing to report.
        let r = report(r#"crs:HasCrop="True" crs:CropTop="0" crs:CropLeft="0" crs:CropBottom="1" crs:CropRight="1" crs:CropAngle="0""#);
        assert_eq!((r.crop, r.ignored.len()), (None, 0));
        let r = report(r#"crs:HasCrop="yes" crs:CropBottom="0.5""#);
        assert_eq!((r.crop, r.ignored), (None, vec!["HasCrop".to_string()]));
    }

    /// Hostile and straightened crops never panic: out-of-range fractions are clamped to the
    /// frame; an inverted, empty, unreadable or straightened crop isn't applied and its keys are
    /// named.
    #[test]
    fn unusable_crops_are_reported_not_applied() {
        let r = report(r#"crs:HasCrop="True" crs:CropTop="-0.5" crs:CropLeft="0.25" crs:CropBottom="7" crs:CropRight="1.0000001""#);
        assert_eq!(r.crop, Some(Crop { top: 0.0, left: 0.25, bottom: 1.0, right: 1.0 }));
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        let all = || CROP_KEYS.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        for bad in [
            r#"crs:CropTop="0.8" crs:CropLeft="0.1" crs:CropBottom="0.2" crs:CropRight="0.9" crs:CropAngle="0""#,
            r#"crs:CropTop="0.5" crs:CropLeft="0.1" crs:CropBottom="0.5" crs:CropRight="0.9" crs:CropAngle="0""#,
            r#"crs:CropTop="2" crs:CropLeft="0.1" crs:CropBottom="3" crs:CropRight="0.9" crs:CropAngle="0""#,
            r#"crs:CropTop="NaN" crs:CropLeft="0.1" crs:CropBottom="0.9" crs:CropRight="0.9" crs:CropAngle="0""#,
            r#"crs:CropTop="0.1" crs:CropLeft="inf" crs:CropBottom="0.9" crs:CropRight="0.9" crs:CropAngle="0""#,
            r#"crs:CropTop="0.1" crs:CropLeft="0.1" crs:CropBottom="0.9" crs:CropRight="" crs:CropAngle="0""#,
            r#"crs:CropTop="0.1" crs:CropLeft="0.1" crs:CropBottom="0.9" crs:CropRight="0.9" crs:CropAngle="1.38""#,
            r#"crs:CropTop="0.1" crs:CropLeft="0.1" crs:CropBottom="0.9" crs:CropRight="0.9" crs:CropAngle="NaN""#,
        ] {
            let r = report(&format!(r#"crs:HasCrop="True" {bad}"#));
            assert_eq!((r.crop, r.ignored, r.applied), (None, all(), 0), "{bad}");
        }
        let r = report(r#"crs:HasCrop="True" crs:CropAngle="-2.5""#);
        assert_eq!(r.ignored, vec!["CropAngle".to_string()], "only the keys the file has");
    }

    /// Corners map as `photocraft-raw`'s orientation maps pixels (`develop::source_xy`).
    #[test]
    fn crops_follow_the_orientation() {
        let c = Crop { top: 0.1, left: 0.2, bottom: 0.6, right: 0.5 };
        let want = [
            (1, Crop { top: 0.1, left: 0.2, bottom: 0.6, right: 0.5 }),
            (2, Crop { top: 0.1, left: 0.5, bottom: 0.6, right: 0.8 }),
            (3, Crop { top: 0.4, left: 0.5, bottom: 0.9, right: 0.8 }),
            (4, Crop { top: 0.4, left: 0.2, bottom: 0.9, right: 0.5 }),
            (5, Crop { top: 0.2, left: 0.1, bottom: 0.5, right: 0.6 }),
            (6, Crop { top: 0.2, left: 0.4, bottom: 0.5, right: 0.9 }),
            (7, Crop { top: 0.5, left: 0.4, bottom: 0.8, right: 0.9 }),
            (8, Crop { top: 0.5, left: 0.1, bottom: 0.8, right: 0.6 }),
            (0, Crop { top: 0.1, left: 0.2, bottom: 0.6, right: 0.5 }),
        ];
        for (o, w) in want {
            let got = c.oriented(o);
            let close = [got.top - w.top, got.left - w.left, got.bottom - w.bottom, got.right - w.right].iter().all(|d| d.abs() < 1e-6);
            assert!(close, "orientation {o}: {got:?}");
        }
        assert_eq!(c.pixels(10, 20), Some((2, 2, 5, 12)));
        assert_eq!(Crop { top: 0.5, left: 0.5, bottom: 0.5001, right: 0.5001 }.pixels(10, 10), Some((5, 5, 6, 6)), "at least a pixel");
        assert_eq!(Crop { top: 0.999, left: 0.999, bottom: 1.0, right: 1.0 }.pixels(10, 10), Some((9, 9, 10, 10)), "inside the frame");
        assert_eq!(c.pixels(0, 10), None);
    }

    #[test]
    fn save_with_crop_round_trips() {
        let p = cr! { contrast: 20.0};
        let crop = Crop { top: 0.125, left: 0.25, bottom: 0.875, right: 0.5 };
        let text = save_with_crop(&p, Some(crop));
        assert!(is_photocraft_xmp(text.as_bytes()));
        let mut back = CameraRaw::default();
        let r = load(&mut back, text.as_bytes()).unwrap();
        assert_eq!((back, r.crop), (p.clone(), Some(crop)));
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        assert_eq!(load(&mut CameraRaw::default(), save(&p).as_bytes()).unwrap().crop, None);
    }

    #[test]
    fn a_sidecar_without_camera_raw_settings_is_none_not_an_error() {
        let darktable = br#"<?xml version="1.0" encoding="UTF-8"?><x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="XMP Core 4.4.0-Exiv2"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:darktable="http://darktable.sf.net/" darktable:xmp_version="5" darktable:raw_params="0" darktable:auto_presets_applied="1"><darktable:history><rdf:Seq><rdf:li darktable:num="0" darktable:operation="exposure" darktable:enabled="1"/></rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut params = cr!(contrast: 5.0);
        assert!(load(&mut params.clone(), darktable).is_err(), "a chosen settings file must hold settings");
        assert_eq!(load_if_any(&mut params, darktable).map(|report| report.is_none()), Ok(true));
        assert_eq!(params, cr!(contrast: 5.0), "nothing applied");
        // One that holds settings loads as before, and what is not XMP is still an error.
        let ours = save(&cr!(exposure: 1.0));
        assert_eq!(load_if_any(&mut params, ours.as_bytes()).unwrap().map(|report| report.applied > 0), Some(true));
        assert_eq!(params.exposure, 1.0);
        assert!(load_if_any(&mut params, b"not xml <").is_err());
    }

    #[test]
    fn a_merge_changes_only_what_the_user_changed() {
        let adobe = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="2" xmp:Label="Holiday" crs:Temperature="5500" crs:WhiteBalance="Custom" crs:Exposure2012="+1.00" crs:HasCrop="True" crs:CropTop="0.1"><dc:subject><rdf:Bag><rdf:li>harbour</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut opened = CameraRaw::default();
        load(&mut opened, adobe).unwrap();
        assert_eq!(merge_sidecar(adobe, Some(adobe), Some(&opened), &opened, None, None).unwrap(), adobe);
        assert_eq!(merge_sidecar(adobe, Some(adobe), None, &opened, Some(2), None).unwrap(), adobe, "the values it holds already");

        let edited = cr!(opened.clone() => contrast: 15.0);
        let out = merge_sidecar(adobe, Some(adobe), Some(&opened), &edited, Some(5), None).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        for kept in [
            "crs:Temperature=\"5500\"",
            "crs:WhiteBalance=\"Custom\"",
            "crs:Exposure2012=\"+1.00\"",
            "crs:CropTop=\"0.1\"",
            "xmp:Label=\"Holiday\"",
            "<rdf:li>harbour</rdf:li>",
        ] {
            assert!(text.contains(kept), "lost {kept}: {text}");
        }
        let mut back = CameraRaw::default();
        let report = load(&mut back, &out).unwrap();
        assert_eq!((back.contrast, back.exposure, report.marks.rating), (15.0, 1.0, 5));
        assert_eq!(merge_sidecar(&out, Some(adobe), Some(&opened), &edited, Some(5), None).unwrap(), out, "saving again changes nothing");

        let out = merge_sidecar(&out, Some(&out), Some(&edited), &edited, Some(0), Some(None)).unwrap();
        assert_eq!(load(&mut CameraRaw::default(), &out).unwrap().marks, Marks::default(), "cleared marks are removed");
        assert!(merge_sidecar(b"not xml <", None, Some(&opened), &edited, None, None).is_err());
    }

    #[test]
    fn settings_removed_since_opening_are_not_written_again_with_another_edit() {
        let packet = |settings: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"{settings}/></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let (seen, now) = (packet(r#" crs:Contrast2012="+20""#), packet(""));
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        let edited = cr!(opened.clone() => clarity: 10.0);
        let out = merge_sidecar(&now, Some(&seen), Some(&opened), &edited, None, None).unwrap();
        let mut back = CameraRaw::default();
        load(&mut back, &out).unwrap();
        assert_eq!((back.clarity, back.contrast), (10.0, 0.0), "the removed contrast does not come back");
        let error = merge_sidecar(&now, Some(&seen), Some(&opened), &cr!(opened.clone() => contrast: 30.0), None, None).unwrap_err();
        assert!(error.contains("Contrast2012"), "{error}");
        // A sidecar that never had settings gets all that is not a default.
        let all = merge_sidecar(&now, Some(&now), Some(&opened), &edited, None, None).unwrap();
        let mut back = CameraRaw::default();
        load(&mut back, &all).unwrap();
        assert_eq!((back.clarity, back.contrast), (10.0, 20.0));
    }

    #[test]
    fn defaults_chosen_over_auto_are_stated_in_a_file_without_settings() {
        let rated = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/></rdf:RDF></x:xmpmeta>"#;
        assert!(Settings::parse(rated).is_err() || Settings::parse(rated).unwrap().entries.is_empty(), "it has no develop settings");
        let auto = cr!(contrast: 25.0);
        let out = merge_sidecar(rated, Some(rated), Some(&auto), &CameraRaw::default(), None, None).unwrap();
        assert!(!Settings::parse(&out).unwrap().entries.is_empty(), "it has settings now");
        let mut back = auto.clone();
        load(&mut back, &out).unwrap();
        assert!(merge_sidecar(rated, Some(rated), Some(&auto), &auto, None, None).unwrap() == rated, "nothing chosen, nothing written");
    }

    /// `20`, `+20.0` and `+20` are one value: a file that got it from another program meanwhile holds the user's already.
    #[test]
    fn a_value_another_program_wrote_in_other_digits_is_no_conflict() {
        let packet = |contrast: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Contrast2012="{contrast}" crs:HasSettings="True"/></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let seen = packet("+10");
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        for held in ["20", "+20.0"] {
            let now = packet(held);
            let out = merge_sidecar(&now, Some(&seen), Some(&opened), &cr!(opened.clone() => contrast: 20.0), None, None);
            assert_eq!(out.unwrap(), now, "{held}: nothing to write");
        }
    }

    /// Another program gave the value the photo opened with other digits: that is no change of theirs, and the user's
    /// edit of it is written. Another value still is one.
    #[test]
    fn a_value_put_in_other_digits_since_opening_does_not_stop_an_edit_of_it() {
        let packet = |contrast: &str, curve: [&str; 3]| {
            let points: String = curve.iter().map(|point| format!("<rdf:li>{point}</rdf:li>")).collect();
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Contrast2012="{contrast}" crs:HasSettings="True" crs:ToneCurveName2012="Custom"><crs:ToneCurvePV2012Red><rdf:Seq>{points}</rdf:Seq></crs:ToneCurvePV2012Red></rdf:Description></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let seen = packet("+0.4", ["0, 0", "10.4, 20", "255, 255"]);
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        let mut edited = cr!(opened.clone() => contrast: 7.0);
        edited.point_curve_red[1] = [40.0, 90.0];
        let merge = |now: &[u8]| merge_sidecar(now, Some(&seen), Some(&opened), &edited, None, None);
        let out = merge(&packet("+0.40", ["0,0", "10.40, 20.0", "255, 255"])).unwrap();
        let mut back = CameraRaw::default();
        load(&mut back, &out).unwrap();
        assert_eq!((back.contrast, back.point_curve_red[1]), (7.0, [40.0, 90.0]));
        for (contrast, point, name) in [("+0.5", "10.4, 20", "Contrast2012"), ("+0.4", "10.5, 20", "ToneCurvePV2012Red")] {
            let refused = merge(&packet(contrast, ["0, 0", point, "255, 255"])).unwrap_err();
            assert!(refused.contains(name), "{refused}");
        }
    }

    /// A file can hold a curve point between whole numbers. Moving it to the whole number beside it is the user's change.
    #[test]
    fn a_curve_point_moved_within_a_whole_number_is_written() {
        let seen = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:HasSettings="True"><crs:ToneCurvePV2012Red><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>10.4, 20</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012Red></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut opened = CameraRaw::default();
        load(&mut opened, seen).unwrap();
        assert_eq!(opened.point_curve_red[1], [10.4, 20.0], "the file's point is kept as it is read");
        let mut moved = opened.clone();
        moved.point_curve_red[1] = [10.0, 20.0];
        let out = merge_sidecar(seen, Some(seen), Some(&opened), &moved, None, None).unwrap();
        let mut back = CameraRaw::default();
        load(&mut back, &out).unwrap();
        assert_eq!(back.point_curve_red[1], [10.0, 20.0]);
        let other = merge_sidecar(seen, Some(seen), Some(&opened), &cr!(opened.clone() => contrast: 5.0), None, None).unwrap();
        assert!(String::from_utf8(other).unwrap().contains("10.4, 20"), "a curve that was not moved keeps the file's point");
    }

    #[test]
    fn a_merge_writes_a_move_within_a_whole_number_a_cleared_reject_and_a_trimmed_label() {
        let packet = |contrast: &str, rating: &str, label: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="{rating}" xmp:Label="{label}" crs:Contrast2012="{contrast}" crs:HasSettings="True"/></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let seen = packet("+0.4", "-1", "Red");
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        assert_eq!(opened.contrast, 0.4, "the file's value is kept as it is read");
        let reset = cr!(opened.clone() => contrast: 0.0);
        let out = merge_sidecar(&seen, Some(&seen), Some(&opened), &reset, None, None).unwrap();
        let mut back = CameraRaw::default();
        load(&mut back, &out).unwrap();
        assert_eq!(back.contrast, 0.0, "a reset from 0.4 is written though both round to 0");
        assert_eq!(merge_sidecar(&seen, Some(&seen), Some(&opened), &opened, None, None).unwrap(), seen, "an untouched control keeps the file's value");

        let cleared = String::from_utf8(merge_sidecar(&seen, Some(&seen), Some(&opened), &opened, Some(0), None).unwrap()).unwrap();
        assert!(!cleared.contains("-1"), "a reject is cleared: {cleared}");

        assert_eq!(merge_sidecar(&seen, Some(&seen), Some(&opened), &opened, None, Some(Some(" Red "))).unwrap(), seen, "the label it holds, padded");
        let tan = String::from_utf8(merge_sidecar(&seen, Some(&seen), Some(&opened), &opened, None, Some(Some(" Tan "))).unwrap()).unwrap();
        assert!(tan.contains("Tan") && !tan.contains(" Tan "), "{tan}");
    }

    /// `xmp:Rating="-1"` in both forms XMP allows, over no rating and over stars, and back.
    #[test]
    fn a_reject_is_written_and_read_as_the_rating_minus_one() {
        let plain = CameraRaw::default();
        let marks = |bytes: &[u8]| load(&mut CameraRaw::default(), bytes).unwrap().marks;
        let rejected = Marks { rating: REJECTED, label: Some("Select".into()) };
        assert!(!Marks { rating: REJECTED, label: None }.is_empty());
        let fresh = save_sidecar(&plain, None, &rejected);
        assert!(fresh.contains("xmp:Rating=\"-1\""), "{fresh}");
        assert_eq!(marks(fresh.as_bytes()), rejected);

        let packet = |inside: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:UserComment="keep-me" crs:HasSettings="True"{inside}</rdf:Description></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let merge = |now: &[u8], rating: i8| merge_sidecar(now, Some(now), Some(&plain), &plain, Some(rating), None).unwrap();
        for held in [">", " xmp:Rating=\"4\">", "><xmp:Rating>4</xmp:Rating>"] {
            let out = merge(&packet(held), REJECTED);
            let text = String::from_utf8(out.clone()).unwrap();
            assert_eq!(marks(&out).rating, REJECTED, "{text}");
            assert!(text.contains("keep-me") && !text.contains("\"4\"") && !text.contains(">4<"), "the one rating there is: {text}");
            assert_eq!(merge(&out, REJECTED), out, "a reject it holds already writes nothing");
        }
        for held in [" xmp:Rating=\"-1\">", "><xmp:Rating>-1</xmp:Rating>"] {
            let seen = packet(held);
            assert_eq!(marks(&seen).rating, REJECTED);
            assert_eq!((marks(&merge(&seen, 0)).rating, marks(&merge(&seen, 3)).rating), (0, 3), "taken back, and stars in its place");
            // Another program rejected the photo since it was opened: stars do not go over that.
            let error = merge_sidecar(&seen, Some(&packet(">")), Some(&plain), &plain, Some(3), None).unwrap_err();
            assert!(error.contains("Rating"), "{error}");
        }
    }

    #[test]
    fn a_property_changed_by_another_program_since_opening_is_not_overwritten() {
        let packet = |exposure: &str, contrast: &str, rating: i8, label: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="{rating}" xmp:Label="{label}" crs:Exposure2012="{exposure}" crs:Contrast2012="{contrast}" crs:HasSettings="True"/></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let seen = packet("+1.00", "0", 1, "Red");
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        let exposed = cr!(opened.clone() => exposure: 2.0);
        let merge = |disk: &[u8], params: &CameraRaw, rating, label| merge_sidecar(disk, Some(&seen), Some(&opened), params, rating, label);

        let refused = merge(&packet("+3.00", "0", 1, "Red"), &exposed, None, None).unwrap_err();
        assert!(refused.contains("Exposure2012"), "{refused}");
        assert!(merge(&packet("+1.00", "0", 4, "Red"), &opened, Some(2), None).unwrap_err().contains("Rating"));
        assert!(merge(&packet("+1.00", "0", 1, "Blue"), &opened, None, Some(Some("Tan"))).unwrap_err().contains("Label"));
        // What someone else changed and the user did not is kept; so is agreeing with it.
        let out = merge(&packet("+1.00", "+30", 4, "Blue"), &exposed, None, None).unwrap();
        let mut back = CameraRaw::default();
        let report = load(&mut back, &out).unwrap();
        assert_eq!((back.exposure, back.contrast, report.marks.rating), (2.0, 30.0, 4));
        assert!(merge(&packet("+1.00", "0", 2, "Red"), &opened, Some(2), None).is_ok());
        // A sidecar that was not there at opening has nothing of the user's to lose to.
        assert!(merge_sidecar(&packet("+3.00", "0", 1, "Red"), None, None, &exposed, None, None).is_err());
    }

    #[test]
    fn what_an_edit_writes_along_is_not_overwritten_when_another_program_changed_it() {
        let packet = |extra: &str, exposure: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="{exposure}" {extra}/></rdf:RDF></x:xmpmeta>"#
            )
            .into_bytes()
        };
        let all = r#"crs:HasSettings="True" crs:ToneCurveName2012="Linear" crs:Version="15.0" crs:ProcessVersion="11.0""#;
        let seen = packet(all, "+1.00");
        let mut opened = CameraRaw::default();
        load(&mut opened, &seen).unwrap();
        let exposed = cr!(opened.clone() => exposure: 2.0);
        let mut curved = opened.clone();
        curved.point_curve = vec![[0.0, 0.0], [128.0, 150.0], [255.0, 255.0]];
        let merge = |disk: &[u8], params: &CameraRaw| merge_sidecar(disk, Some(&seen), Some(&opened), params, None, None);

        for (theirs, params, name) in [
            (all.replace(r#"HasSettings="True""#, r#"HasSettings="False""#), &exposed, "HasSettings"),
            (all.replace("Linear", "Medium Contrast"), &curved, "ToneCurveName2012"),
            (all.replace(r#"crs:Version="15.0""#, ""), &exposed, "Version"),
            (all.replace(r#"crs:ProcessVersion="11.0""#, ""), &exposed, "ProcessVersion"),
        ] {
            let refused = merge(&packet(&theirs, "+1.00"), params).unwrap_err();
            assert!(refused.contains(name), "{name}: {refused}");
        }
        // Left alone by an edit that does not write it.
        let out = merge(&packet(&all.replace("Linear", "Medium Contrast"), "+1.00"), &exposed).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("Medium Contrast"));
        // Already what would be written.
        assert!(merge(&packet(&all.replace("Linear", "Custom"), "+1.00"), &curved).is_ok());
        assert!(merge(&seen, &exposed).is_ok() && merge(&seen, &curved).is_ok());
    }
}

#[cfg(test)]
#[path = "camera_raw_split_toning_tests.rs"]
mod split_toning_tests;
