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
    "AlreadyApplied",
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

/// A photo's star rating (`xmp:Rating`) and colour label (`xmp:Label`), which a raw file's
/// sidecar carries beside its settings (RAW Develop's Done writes them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The stars, 0 to 5 (a reject rating other applications write reads as none).
    pub rating: u8,
    /// The label's name as written (`Select`, `Second`, …).
    pub label: Option<String>,
}

impl Marks {
    /// No rating and no label.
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

/// Verified Camera Raw process versions whose slider math matches PhotoCraft's filter
/// (PV5 = 11.0 / `PrVe` 184549376 and PV6 = 15.4 / `PrVe` 251920384).
const VERIFIED_FILTER_PROCESS_VERSIONS: &[&str] = &["11.0", "15.4"];

/// Default no-op camera profiles written by Camera Raw Filter on rendered images.
const DEFAULT_FILTER_CAMERA_PROFILES: &[&str] = &["Default Color", "Embedded"];

/// Fields of a raw-file crop, which the RAW Develop Filter does not have.
fn is_crop_key(name: &str) -> bool {
    name == "HasCrop" || CROP_KEYS.contains(&name) || name.starts_with("Crop")
}

/// Parse a non-negative integer grain seed (rejecting negative numbers, fractions and text).
fn parse_grain_seed(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()
}

/// Validate a filter XMP packet with the bounded strict XML reader before the lenient sidecar
/// parser reads it: rejects unclosed or mismatched tags, trailing garbage, NUL bytes and any
/// `<!DOCTYPE` declaration while accepting a leading UTF-8 BOM and `<?xpacket ...?>` wrappers.
fn validate_filter_xml(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_XMP_BYTES {
        return Err("the settings file is too large".into());
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err("not a Camera Raw settings file (not UTF-8 text)".into());
    }
    if bytes.contains(&0) {
        return Err("not a Camera Raw settings file (contains NUL byte)".into());
    }
    let stripped = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let options = craft_xml::Options { doctype: craft_xml::Doctype::Reject, ..craft_xml::Options::default() }
        .with_limits(craft_xml::Limits { max_input: MAX_XMP_BYTES, ..craft_xml::Limits::DEFAULT })
        .strict();
    options.parse(stripped).map_err(|e| format!("not a Camera Raw settings file ({e})"))?;
    Ok(())
}

/// Filter-only handling of processing modes and dependent settings that raw sidecar [`load`]
/// tolerates as metadata or neutral: returns `true` when `name` was handled here.
fn apply_filter_setting(report: &mut LoadReport, name: &str, val: &Value) -> bool {
    match name {
        "ProcessVersion" => {
            if !matches!(val, Value::Text(v) if VERIFIED_FILTER_PROCESS_VERSIONS.contains(&v.trim())) {
                report.ignored.push(name.to_string());
            }
            true
        }
        "CameraProfile" => {
            if !matches!(val, Value::Text(v) if DEFAULT_FILTER_CAMERA_PROFILES.contains(&v.trim())) {
                report.ignored.push(name.to_string());
            }
            true
        }
        "WhiteBalance" => {
            // "As Shot" is only neutral when Temperature and Tint stay 0; checked after scalars load.
            if !matches!(val, Value::Text(v) if v.trim() == "Custom") {
                report.ignored.push(name.to_string());
            }
            true
        }
        "GrainSeed" => {
            // `filter.cameraRaw` develops with `DevelopInputs::default().seed == 0`; any other
            // numeric seed is idle only when GrainAmount is 0 (checked after scalars load).
            if !matches!(val, Value::Text(v) if parse_grain_seed(v) == Some(0)) {
                report.ignored.push(name.to_string());
            }
            true
        }
        _ => filter_scalar_out_of_range(report, name, val),
    }
}

/// A slider whose recorded number lies outside its range: the sidecar loader clamps it, but the
/// filter would then play a different look than the file records, so it is named and not applied
/// (exactly at a limit is in range). A value that is not a number is named by [`apply_text`].
fn filter_scalar_out_of_range(report: &mut LoadReport, name: &str, val: &Value) -> bool {
    let Some((_, _, lo, hi)) = SCALARS.iter().find(|(n, ..)| *n == name) else {
        return false;
    };
    match val {
        Value::Text(t) if number(t).is_some_and(|v| !(*lo..=*hi).contains(&v)) => {
            report.ignored.push(name.to_string());
            true
        }
        _ => false,
    }
}

/// The three parametric curve splits are one setting and must be strictly increasing, as the
/// recorded-step adapter and the PSD exporter require. When the loaded splits are not, the split
/// keys the file holds are named.
fn check_filter_splits(report: &mut LoadReport, settings: &Settings, params: &CameraRaw) {
    const SPLITS: [&str; 3] = ["ParametricShadowSplit", "ParametricMidtoneSplit", "ParametricHighlightSplit"];
    let [a, b, c] = params.curve_splits;
    if a < b && b < c {
        return;
    }
    for name in SPLITS {
        if settings.entries.iter().any(|(n, _)| n == name) && !report.ignored.iter().any(|i| i == name) {
            report.ignored.push(name.to_string());
        }
    }
}

/// Drop filter-only settings that proved neutral after all scalars loaded: `"As Shot"` white
/// balance with zero incremental Temperature and Tint, and a valid integer `GrainSeed` while grain is off.
fn drop_idle_filter_parts(report: &mut LoadReport, settings: &Settings, params: &CameraRaw) {
    let wb_neutral = params.temperature == 0.0 && params.tint == 0.0 && settings.text("WhiteBalance").is_some_and(|v| v.trim() == "As Shot");
    let grain_seed_idle = params.grain_amount == 0.0 && settings.text("GrainSeed").is_some_and(|v| parse_grain_seed(v).is_some());
    report.ignored.retain(|name| match name.as_str() {
        "WhiteBalance" => !wb_neutral,
        "GrainSeed" => !grain_seed_idle,
        _ => true,
    });
}

/// Apply a Camera Raw settings file over `params`. Fails on input that isn't XMP or holds no
/// Camera Raw settings; never panics on malformed input.
pub fn load(params: &mut CameraRaw, bytes: &[u8]) -> Result<LoadReport, String> {
    load_inner(params, bytes, true)
}

/// [`load`] for a RAW Develop Filter step: validates well-formed XML (no DOCTYPE), requires at
/// least one `crs:` entry, skips raw-file crop fields, and reports unverified `ProcessVersion`,
/// active unsupported `WhiteBalance`, non-default `CameraProfile`, active non-default
/// `GrainSeed`, sliders outside their range (which [`load`] clamps) and curve splits that are
/// not strictly increasing.
pub fn load_filter(params: &mut CameraRaw, bytes: &[u8]) -> Result<LoadReport, String> {
    load_inner(params, bytes, false)
}

fn load_inner(params: &mut CameraRaw, bytes: &[u8], include_crop: bool) -> Result<LoadReport, String> {
    if !include_crop {
        validate_filter_xml(bytes)?;
    }
    let settings = Settings::parse(bytes).map_err(|e| e.to_string())?;
    if !include_crop && settings.entries.is_empty() {
        return Err("no Camera Raw settings in the file".into());
    }
    let mut next = params.clone();
    let mut report = LoadReport::default();
    for (name, val) in &settings.entries {
        if !include_crop && (is_crop_key(name) || apply_filter_setting(&mut report, name, val)) {
            continue;
        }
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
    if !include_crop {
        drop_idle_filter_parts(&mut report, &settings, &next);
        check_filter_splits(&mut report, &settings, &next);
    }
    report.marks = Marks { rating: settings.rating.and_then(|r| u8::try_from(r).ok()).unwrap_or(0), label: settings.label.clone() };
    if include_crop {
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
    }
    *params = next;
    Ok(report)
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
/// Done writes it. A rating of 0 and no label write neither.
pub fn save_sidecar(params: &CameraRaw, crop: Option<Crop>, marks: &Marks) -> String {
    build_settings(params, crop, marks).to_xmp(TOOLKIT)
}

/// Builds the Camera Raw settings for a rendered image whose pixels already carry the develop
/// adjustments (`crs:AlreadyApplied="True"`) and merges them into `existing` XMP if present,
/// keeping all non-`crs:` fields of `existing` intact. When `existing` is `None`, returns a new
/// XMP packet. On any merge error, returns `existing` unchanged without adding settings. This
/// includes malformed XML, a missing `rdf:RDF` in `existing`, complexity limits exceeded by a
/// packet, errors while building the merged packet, and failure to read back the written settings.
pub fn merge_applied(existing: Option<&str>, params: &CameraRaw, crop: Option<Crop>) -> String {
    let mut settings = build_settings(params, crop, &Marks::default());
    settings.set("AlreadyApplied", "True");
    match existing {
        None => settings.to_xmp(TOOLKIT),
        Some(xmp) => {
            let fresh = to_element_xmp(&settings);
            let rules = craft_metadata::MergeRules { owned: &["crs:*"], owned_if_present: &[], namespaces: &[] };
            craft_metadata::merge_xmp(xmp, &fresh, rules).unwrap_or_else(|_| xmp.to_owned())
        }
    }
}

fn build_settings(params: &CameraRaw, crop: Option<Crop>, marks: &Marks) -> Settings {
    let mut p = params.clone();
    let wb = if p.temperature != 0.0 || p.tint != 0.0 { "Custom" } else { "As Shot" };
    let mut settings = Settings {
        rating: (marks.rating > 0).then(|| marks.rating.min(5) as i8),
        label: marks.label.clone().filter(|label| !label.trim().is_empty()),
        ..Settings::default()
    };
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
    if let Some(c) = crop {
        settings.set_crop(c);
    }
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

/// Serialises `settings` with element-form `crs:` properties so [`craft_metadata::merge_xmp`] can
/// splice them into an existing packet.
fn to_element_xmp(settings: &Settings) -> String {
    let mut out = format!(
        "<x:xmpmeta xmlns:x=\"{}\" x:xmptk=\"{TOOLKIT}\">\n <rdf:RDF xmlns:rdf=\"{}\">\n  <rdf:Description rdf:about=\"\" xmlns:crs=\"{CRS_NS}\">\n",
        craft_crs::META_NS,
        craft_crs::RDF_NS,
    );
    for (name, value) in &settings.entries {
        if !craft_xml::is_name(name) || name.contains(':') {
            continue;
        }
        match value {
            Value::Text(text) => {
                out.push_str(&format!("   <crs:{name}>{}</crs:{name}>\n", craft_xml::esc(text)));
            }
            Value::Seq(items) => {
                out.push_str(&format!("   <crs:{name}>\n    <rdf:Seq>\n"));
                for item in items {
                    out.push_str(&format!("     <rdf:li>{}</rdf:li>\n", craft_xml::esc(item)));
                }
                out.push_str(&format!("    </rdf:Seq>\n   </crs:{name}>\n"));
            }
            Value::Structured(_) => {}
        }
    }
    out.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n");
    out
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
    fn load_filter_rejects_damaged_xml_even_with_valid_exposure() {
        let truncated = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></rdf:RDF>"#
        );
        let mismatched = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></x:xmpmeta></rdf:RDF>"#
        );
        let doctype = format!(
            r#"<!DOCTYPE x [<!ENTITY e "1">]><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></rdf:RDF></x:xmpmeta>"#
        );
        let trailing = format!("{}trailing", with(r#"crs:Exposure2012="+1.00""#));
        for bad in [&truncated, &mismatched, &doctype, &trailing] {
            let mut p = CameraRaw::default();
            assert!(load_filter(&mut p, bad.as_bytes()).is_err(), "{bad}");
            assert_eq!(p, CameraRaw::default());
        }
        // Valid packet with UTF-8 BOM and xpacket wrapper still loads cleanly.
        let own = save(&cr! { exposure: 1.0 });
        let wrapped = format!("\u{feff}<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{own}\n<?xpacket end=\"w\"?>");
        let mut p = CameraRaw::default();
        let r = load_filter(&mut p, wrapped.as_bytes()).unwrap();
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        assert_eq!(p.exposure, 1.0);
    }

    #[test]
    fn load_filter_refuses_rating_and_label_only_while_sidecar_load_keeps_them() {
        let rating_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#;
        let label_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Label="Select"/></rdf:RDF></x:xmpmeta>"#;
        for marks_only in [rating_only, label_only] {
            assert!(load_filter(&mut CameraRaw::default(), marks_only.as_bytes()).is_err(), "{marks_only}");
            let sidecar = load(&mut CameraRaw::default(), marks_only.as_bytes()).unwrap();
            assert!(!sidecar.marks.is_empty());
        }
    }

    #[test]
    fn load_filter_reports_unverified_modes_profile_and_active_grain_seed() {
        let filter_report = |attrs: &str| load_filter(&mut CameraRaw::default(), with(attrs).as_bytes()).unwrap();
        // Verified process versions, default filter profiles, and Custom / neutral As Shot white balance pass.
        for ok in [
            r#"crs:ProcessVersion="11.0" crs:Exposure2012="+0.5""#,
            r#"crs:ProcessVersion="15.4" crs:WhiteBalance="Custom" crs:IncrementalTemperature="+10""#,
            r#"crs:ProcessVersion="15.4" crs:WhiteBalance="As Shot" crs:Exposure2012="+0.5""#,
            r#"crs:CameraProfile="Default Color" crs:Exposure2012="+0.5""#,
            r#"crs:CameraProfile="Embedded" crs:Exposure2012="+0.5""#,
            r#"crs:GrainAmount="0" crs:GrainSeed="2834497962" crs:Exposure2012="+0.5""#,
            r#"crs:GrainAmount="15" crs:GrainSeed="0""#,
        ] {
            let r = filter_report(ok);
            assert!(r.ignored.is_empty(), "{ok}: {:?}", r.ignored);
        }
        // Unverified process version, unsupported WB, non-default CameraProfile, and active/damaged GrainSeed are named.
        for (attrs, expected) in [
            (r#"crs:ProcessVersion="6.7" crs:Exposure2012="+0.5""#, "ProcessVersion"),
            (r#"crs:WhiteBalance="Auto" crs:Exposure2012="+0.5""#, "WhiteBalance"),
            (r#"crs:WhiteBalance="Daylight" crs:Exposure2012="+0.5""#, "WhiteBalance"),
            (r#"crs:WhiteBalance="As Shot" crs:IncrementalTemperature="+10""#, "WhiteBalance"),
            (r#"crs:CameraProfile="Adobe Monochrome" crs:Exposure2012="+0.5""#, "CameraProfile"),
            (r#"crs:CameraProfile="Adobe Vivid" crs:Exposure2012="+0.5""#, "CameraProfile"),
            (r#"crs:CameraProfile="" crs:Exposure2012="+0.5""#, "CameraProfile"),
            (r#"crs:GrainAmount="15" crs:GrainSeed="2834497962""#, "GrainSeed"),
            (r#"crs:GrainAmount="0" crs:GrainSeed="abc""#, "GrainSeed"),
            (r#"crs:GrainAmount="15" crs:GrainSeed="++0""#, "GrainSeed"),
            (r#"crs:GrainAmount="0" crs:GrainSeed="++0""#, "GrainSeed"),
            (r#"crs:GrainAmount="15" crs:GrainSeed="++1""#, "GrainSeed"),
            (r#"crs:GrainAmount="0" crs:GrainSeed="++1""#, "GrainSeed"),
        ] {
            let r = filter_report(attrs);
            assert_eq!(r.ignored, vec![expected.to_string()], "{attrs}: {r:?}");
        }
        // Raw sidecar `load` keeps tolerating these metadata/neutral keys.
        let sidecar =
            report(r#"crs:ProcessVersion="6.7" crs:WhiteBalance="Auto" crs:CameraProfile="Adobe Monochrome" crs:GrainAmount="15" crs:GrainSeed="2834497962""#);
        assert!(sidecar.ignored.is_empty(), "{:?}", sidecar.ignored);
    }

    #[test]
    fn load_filter_names_out_of_range_sliders_and_unordered_splits_while_sidecar_load_clamps() {
        let filter_report = |attrs: &str| load_filter(&mut CameraRaw::default(), with(attrs).as_bytes()).unwrap();
        // Exactly at a limit, and the default splits, are in range.
        for ok in [
            r#"crs:Exposure2012="+5.00" crs:Contrast2012="-100""#,
            r#"crs:SplitToningShadowHue="360" crs:SharpenRadius="0.5""#,
            r#"crs:ParametricShadowSplit="10" crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="90""#,
            r#"crs:ParametricShadowSplit="25""#,
        ] {
            let r = filter_report(ok);
            assert!(r.ignored.is_empty(), "{ok}: {:?}", r.ignored);
        }
        for (attrs, expected) in [
            (r#"crs:Exposure2012="99""#, vec!["Exposure2012"]),
            (r#"crs:Exposure2012="+6.00" crs:Contrast2012="5""#, vec!["Exposure2012"]),
            (r#"crs:Contrast2012="-100.5""#, vec!["Contrast2012"]),
            (r#"crs:SharpenRadius="0.4""#, vec!["SharpenRadius"]),
            (r#"crs:SplitToningShadowHue="361""#, vec!["SplitToningShadowHue"]),
            (r#"crs:ParametricShadowSplit="101""#, vec!["ParametricShadowSplit"]),
            (
                r#"crs:ParametricShadowSplit="80" crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="20""#,
                vec!["ParametricShadowSplit", "ParametricMidtoneSplit", "ParametricHighlightSplit"],
            ),
            (r#"crs:ParametricShadowSplit="80""#, vec!["ParametricShadowSplit"]),
            (r#"crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="50""#, vec!["ParametricMidtoneSplit", "ParametricHighlightSplit"]),
        ] {
            let r = filter_report(attrs);
            assert_eq!(r.ignored, expected, "{attrs}: {r:?}");
        }
        // The sidecar loader keeps clamping and accepting unordered splits.
        let mut p = CameraRaw::default();
        let r = load(&mut p, with(r#"crs:Exposure2012="99" crs:ParametricShadowSplit="80" crs:ParametricMidtoneSplit="50""#).as_bytes()).unwrap();
        assert!(r.ignored.is_empty(), "{:?}", r.ignored);
        assert_eq!(p.exposure, 5.0);
    }
}

#[cfg(test)]
#[path = "camera_raw_split_toning_tests.rs"]
mod split_toning_tests;
