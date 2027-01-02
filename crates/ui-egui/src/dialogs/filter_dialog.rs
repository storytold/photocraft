//! Filter and command parameter dialogs, generated from engine command parameter specs, with live
//! on-canvas preview and an in-dialog preview window (#3769).
//!
//! The dialogs are `HostedParamDialog`s opened through `dialogs::params::open_param`: the framework
//! draws the rows from [`params`], keeps the values, remembers them and answers OK as a
//! `ParamResult`, which [`run_command`] runs.
//!
//! The preview runs the *same engine command* on the downsampled proxy document (pixel-sized
//! parameters scaled by the proxy factor), so what you preview is what you get.

use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::render_cmds::PICTURE_FRAME;
use std::sync::{Arc, Mutex, PoisonError};

use craft::behavior::{IconId, NumberCodec};
use craft::host::{PickRequest, Picked};
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{Alert, DialogId, HostedAlert, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamLayout, ParamResult};
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::memory::{MemoryStage, SaveKey};
use craft::ui::runtime::requests::PathKind;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::text::NumberField;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::Document;
use photocraft_engine::color_cmds::ColorSettings;
use photocraft_engine::installed_profiles::InstalledProfile;

use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) mod artboard_from_layers_preset;
mod color_settings_presets;
pub(crate) mod emboss_angle;
#[path = "match_color_dialog.rs"]
mod match_color_dialog;
pub(crate) use artboard_from_layers_preset::reconcile as reconcile_artboard_preset;
pub(crate) mod rows;
pub(crate) mod warp_text_styles;
pub(crate) use color_settings_presets::{
    COMMAND as COLOR_SETTINGS_COMMAND, gamma_alert_id as color_settings_alert_id, reconcile as reconcile_color_settings, row as color_settings_preset_row,
    text_gamma_rows as color_settings_text_gamma_rows,
};
pub(crate) use rows::{REPLACE_COLOR, SAMPLE_TOOL, installed_choices as installed_profile_choices, replace_color_sample};

const MATCH_COLOR: &str = "image.adjustments.matchColor";
const MATCH_COLOR_SELECTIONS: &str = "__matchColorSelections";
const MATCH_COLOR_TARGET_SELECTED: &str = "__matchColorTargetSelected";
const MATCH_COLOR_SELECTION_FLAGS: [&str; 2] = ["useSelectionInSource", "useSelectionInTarget"];
pub(crate) const SCALE_EFFECTS: &str = "layer.layerStyle.scaleEffects";
pub(crate) const GLOBAL_LIGHT: &str = "layer.layerStyle.globalLight";
const MEDIAN: &str = "filter.noise.median";
const MOTION_BLUR: &str = "filter.blur.motionBlur";
/// The Radius Round Corners' dialog opens at, in px.
const ROUND_CORNERS_RADIUS: f64 = 10.0;
pub(crate) const COLOR_HALFTONE: &str = "filter.pixelate.colorHalftone";
const COLOR_HALFTONE_CHANNELS: [&str; 4] = ["channel1", "channel2", "channel3", "channel4"];
const CONVERT_PROFILE: &str = "edit.convertToProfile";
const CONVERT_DITHER_ENABLED: &str = "__convertDitherEnabled";
const CONVERT_FLATTEN_ENABLED: &str = "__convertFlattenEnabled";
#[cfg(test)]
pub(crate) const MATCH_COLOR_DESTINATION: &str = "__matchColorDestination";
/// The key of the document id Lens Blur captures at open (see [`validate_lens_blur_document`]).
const LENS_BLUR_DOCUMENT: &str = "lensBlurDocument";
/// The captured key naming the document Assign Profile opened on, whose own profile its opening choice is (#14233).
const ASSIGN_PROFILE_DOCUMENT: &str = "assignProfileDocument";
/// The captured key of a fingerprint of that document's ICC tag when the dialog opened.
const ASSIGN_PROFILE_TAG: &str = "assignProfileTag";
/// The captured key of the entry the dialog opened on, when its choice came from the document.
const ASSIGN_PROFILE_OPENED_ON: &str = "assignProfileOpenedOn";

/// Round Corners' radius is required by the command (no default), so the dialog opens at 10 px: at the
/// range's 1 px minimum the first preview would show almost no rounding (#9820).
fn round_corners_default(command: &str, p: &mut Param) {
    if command == "shape.roundCorners"
        && p.key == "radius"
        && let ParamKind::Range { default, .. } = &mut p.kind
    {
        *default = ROUND_CORNERS_RADIUS;
    }
}

/// Dust & Scratches' slider tracks as `(value, position)` pairs: small values get most of the track, linear up to
/// radius 100 and threshold 128, and larger values are compressed into the rest. The knots are hand-picked round numbers.
const DUST_RADIUS_TRACK: &[(f64, f64)] = &[(1.0, 0.0), (100.0, 0.55), (200.0, 0.8), (500.0, 1.0)];
const DUST_THRESHOLD_TRACK: &[(f64, f64)] = &[(0.0, 0.0), (128.0, 0.7), (160.0, 0.85), (255.0, 1.0)];

/// The tracks of the filters below, from the places where the reference application puts these values.
const MEDIAN_RADIUS_TRACK: &[(f64, f64)] =
    &[(1.0, 0.0), (2.0, 0.005), (10.0, 0.05), (25.0, 0.13), (50.0, 0.27), (100.0, 0.54), (175.0, 0.75), (250.0, 0.87), (375.0, 0.95), (500.0, 1.0)];
const EMBOSS_AMOUNT_TRACK: &[(f64, f64)] = &[(1.0, 0.0), (48.0, 0.25), (94.0, 0.5), (178.0, 0.75), (261.0, 0.88), (500.0, 1.0)];
/// Motion Blur's Distance and Box Blur's Radius, 1 to 2000 px, were measured within 1 % of each other.
const LONG_BLUR_TRACK: &[(f64, f64)] = &[(1.0, 0.0), (46.0, 0.25), (190.0, 0.5), (654.0, 0.75), (2000.0, 1.0)];
/// The Radius of Gaussian Blur, High Pass and Unsharp Mask, 0.1 to 1000 px: the places measured for each lie on one curve.
const RADIUS_TRACK: &[(f64, f64)] = &[
    (0.1, 0.0),
    (1.0, 0.05),
    (2.4, 0.125),
    (4.6, 0.25),
    (8.9, 0.375),
    (10.0, 0.4),
    (36.0, 0.5),
    (90.0, 0.625),
    (100.0, 0.64),
    (159.0, 0.75),
    (187.0, 0.8),
    (250.0, 0.82),
    (425.0, 0.875),
    (500.0, 0.88),
    (705.0, 0.94),
    (1000.0, 1.0),
];
const UNSHARP_AMOUNT_TRACK: &[(f64, f64)] =
    &[(1.0, 0.0), (23.0, 0.125), (46.0, 0.25), (92.0, 0.5), (130.0, 0.625), (175.0, 0.75), (194.0, 0.8), (252.0, 0.875), (338.0, 0.94), (500.0, 1.0)];
/// Unsharp Mask's Threshold and Trace Contour's Level, 0 to 255, which lie on one curve as well.
const LEVEL_TRACK: &[(f64, f64)] = &[
    (0.0, 0.0),
    (22.0, 0.125),
    (45.0, 0.25),
    (92.0, 0.5),
    (114.0, 0.625),
    (136.0, 0.75),
    (146.0, 0.8),
    (152.0, 0.83),
    (169.0, 0.875),
    (192.0, 0.94),
    (223.0, 0.98),
    (255.0, 1.0),
];
/// Above 10 px Gaussian Blur's slider sets whole pixels (#30272). The field keeps the tenths of a typed radius.
const GAUSSIAN_BLUR_RADIUS: SliderScale = SliderScale::custom(
    |radius, low, high| SliderScale::Table(RADIUS_TRACK).position(&(low..=high), radius),
    |place, low, high| {
        let radius = SliderScale::Table(RADIUS_TRACK).value_at(&(low..=high), place);
        if radius > 10.0 { radius.round() } else { radius }
    },
);

/// Gives the slider of a filter's row its own scale, where the reference application has one.
fn filter_slider_scale(command: &str, p: &mut Param) {
    let ParamKind::Range { scale, .. } = &mut p.kind else { return };
    *scale = match (command, p.key.as_str()) {
        ("filter.blur.boxBlur", "radius") | ("filter.blur.motionBlur", "distance") => SliderScale::Table(LONG_BLUR_TRACK),
        ("filter.blur.gaussianBlur", "radius") => GAUSSIAN_BLUR_RADIUS,
        ("filter.blur.smartBlur", "radius" | "threshold") => SliderScale::Linear,
        ("filter.noise.dustAndScratches", "radius") => SliderScale::Table(DUST_RADIUS_TRACK),
        ("filter.noise.dustAndScratches", "threshold") => SliderScale::Table(DUST_THRESHOLD_TRACK),
        ("filter.blurGallery.pathBlur", "taper") => {
            const TAPER: SliderScale = SliderScale::Table(&[(0.0, 0.0), (20.0, 0.5), (100.0, 1.0)]);
            SliderScale::custom(|value, min, max| TAPER.position(&(min..=max), value), |position, min, max| TAPER.value_at(&(min..=max), position).round())
        }
        ("filter.distort.wave", "generators" | "wavelengthMin" | "wavelengthMax" | "amplitudeMin" | "amplitudeMax") => SliderScale::Linear,
        ("filter.noise.median", "radius") => SliderScale::Table(MEDIAN_RADIUS_TRACK),
        ("filter.noise.addNoise", "amount") => SliderScale::Linear,
        ("filter.other.highPass" | "filter.sharpen.unsharpMask", "radius") => SliderScale::Table(RADIUS_TRACK),
        // The measured 1 and 2.5 px marks sit near 17% and 28% of the track (#32033).
        ("filter.sharpen.smartSharpen", "radius") => SliderScale::Power(2.5),
        ("filter.sharpen.unsharpMask", "amount") => SliderScale::Table(UNSHARP_AMOUNT_TRACK),
        ("filter.sharpen.unsharpMask", "threshold") | ("filter.stylize.traceContour", "level") => SliderScale::Table(LEVEL_TRACK),
        ("filter.stylize.emboss", "amount") => SliderScale::Table(EMBOSS_AMOUNT_TRACK),
        ("select.modify.feather", "radius") => SliderScale::Linear,
        _ => return,
    };
}

/// Narrows Color Halftone's four screen-angle rows to -360..=360 degrees in the dialog; the
/// command keeps -10000..10000 for scripts and recorded actions (#27322).
fn color_halftone_angle_range(command: &str, p: &mut Param) {
    if command == COLOR_HALFTONE
        && COLOR_HALFTONE_CHANNELS.contains(&p.key.as_str())
        && let ParamKind::Range { min, max, .. } = &mut p.kind
    {
        *min = -360.0;
        *max = 360.0;
    }
}

/// The decimals of the Rotate Canvas angle: it keeps hundredths of a degree, so the ruler's
/// straightening angle reaches the dialog as 33.69 and not 33.7 (#12035).
const ARBITRARY_ANGLE_DECIMALS: u32 = 2;

/// The decimals of Gaussian Blur's Radius: its smallest radius is 0.1 px.
const GAUSSIAN_BLUR_RADIUS_DECIMALS: u32 = 1;

/// The decimals of Feather's radius, as typed, shown and sent (#27210).
const FEATHER_RADIUS_DECIMALS: usize = 1;

const HDR_TONING: &str = "image.adjustments.hdrToning";
const SHADOWS_HIGHLIGHTS: &str = super::shadows_highlights_dialog::COMMAND;
/// The decimals and arrow step of Shadows/Highlights' Black Clip and White Clip, in percent.
const SHADOWS_HIGHLIGHTS_CLIP_DECIMALS: u32 = 3;
const SHADOWS_HIGHLIGHTS_CLIP_STEP: f64 = 0.001;

/// Parameter keys measured in pixels (scaled for proxy previews).
fn is_pixel_param(key: &str) -> bool {
    matches!(
        key,
        "radius"
            | "distance"
            | "cellSize"
            | "horizontal"
            | "vertical"
            | "height"
            | "wavelengthMin"
            | "wavelengthMax"
            | "amplitudeMin"
            | "amplitudeMax"
            | "maxRadius"
            | "size"
            | "blur"
            | "speed"
            | "shadowRadius"
            | "highlightRadius"
    )
}

/// Defringe's Width names its range on hover, without a unit, as the reference application does (#30577).
fn defringe_width_tooltip(command: &str, p: Param) -> Param {
    if command == "layer.matting.defringe" && p.key == "width" { p.tooltip(tl!("Minimum: 1, Maximum: 200")) } else { p }
}

/// A range field's unit, with the precision and step of the rows that set them with it. Unsharp Mask uses tenths of a
/// pixel, including the 0.1 px minimum. A plain "px" label instead of the pixel unit kind keeps the field at the default
/// precision, so it shows what the preview and Apply use: the pixel kind would show whole pixels.
fn range_unit(command: &str, p: Param) -> Param {
    let ParamKind::Range { max, .. } = p.kind else { return p };
    let p = if command == "filter.noise.dustAndScratches" && matches!(p.key.as_str(), "radius" | "threshold") { p.whole_only_inline_range() } else { p };
    if command == "filter.sharpen.unsharpMask" && p.key == "radius" {
        // A typed value rounds to tenths. Snapped to the step instead, 2.55 went down to 2.5 (#32361).
        p.decimals(1).typed_decimals(1).unit_label(Label::from(tl!("px")))
    } else if command == "filter.blur.boxBlur" && p.key == "radius" {
        p.unit(UnitKind::Pixels).refuse_typed_decimal()
    } else if command == SHADOWS_HIGHLIGHTS && matches!(p.key.as_str(), "blackClip" | "whiteClip") {
        // Black Clip and White Clip keep thousandths of a percent; Up and Down step 0.001, Shift ten times that (#26556).
        p.decimals(SHADOWS_HIGHLIGHTS_CLIP_DECIMALS).arrow_step(SHADOWS_HIGHLIGHTS_CLIP_STEP).unit(UnitKind::Percent)
    } else if command == "filter.blur.surfaceBlur" && p.key == "radius" {
        p.unit(UnitKind::Pixels).refuse_typed_decimal()
    } else if command == "filter.blur.surfaceBlur" && p.key == "threshold" {
        p.unit_label(Label::from(tl!("levels"))).refuse_typed_decimal()
    } else if (command == "filter.distort.displace" && matches!(p.key.as_str(), "horizontal" | "vertical"))
        || (command == "filter.distort.wave" && matches!(p.key.as_str(), "wavelengthMin" | "wavelengthMax" | "amplitudeMin" | "amplitudeMax"))
    {
        // Percentages of the map's shift (Displace) and Wave's wavelengths/amplitudes stay in `is_pixel_param` so proxy
        // previews still divide them, while their fields and range alerts show bare whole numbers (#29513, #32445).
        p.decimals(0)
    } else if command == warp_text_styles::COMMAND {
        // Bend and both distortions: whole percents that show their plus sign and read it back. A typed "." is dropped (#32428).
        p.decimals(0).unit(UnitKind::Percent).explicit_plus().refuse_typed_decimal()
    } else if command == rows::SHAPE_BLUR && p.key == "radius" {
        p.unit(UnitKind::Pixels).refuse_typed_decimal()
    } else if is_pixel_param_of(command, &p.key) {
        let pixels = p.unit(UnitKind::Pixels);
        if command == MEDIAN && pixels.key == "radius" { pixels.whole_only_inline_range() } else { pixels }
    } else if p.key == "angle" {
        p.unit(UnitKind::Degrees)
    } else if command == rows::RADIAL_BLUR && p.key == "amount" {
        // Without the percent unit, also set the field's precision for fractions in older smart filters.
        p.typed_decimals(0)
    } else if (p.key == "amount" && (max <= 500.0 || command == "filter.distort.ripple"))
        || (command == "filter.sharpen.smartSharpen" && p.key == "reduceNoise")
    {
        p.unit(UnitKind::Percent)
    } else {
        p
    }
}

/// Reduce Noise, Smart Sharpen's noise field and Dust & Scratches' Radius use plain integer limits while their fields keep
/// the unit. Match the form's localized alert, since several fields can already be at a limit and typing past it need not
/// change the stored value (#31745, #32036).
pub(super) fn reworded_range_alert(ctx: &egui::Context, command: &str, alert: Alert<'static>) -> Alert<'static> {
    let filter = filter_of(command);
    let (title, limits, unit) = match filter.as_ref() {
        "filter.noise.reduceNoise" => (title_of("Reduce Noise…"), 0.0..=100.0, UnitKind::Percent),
        "filter.sharpen.smartSharpen" => (Label::from(tl!("PhotoCraft")), 0.0..=100.0, UnitKind::Percent),
        "filter.noise.dustAndScratches" => (Label::from(tl!("Dust & Scratches")), 1.0..=500.0, UnitKind::Pixels),
        _ => return alert,
    };
    let env = Env::of_root(ctx);
    let mut plain = craft::ui::text::RangeAlert::new(0.0, 0.0, limits);
    plain.whole = true;
    let mut with_unit = plain.clone();
    with_unit.unit_kind = Some(unit);
    let message = |alert: Alert<'static>| {
        let fields = HostedAlert::new(alert).json_fields();
        fields.as_ref().and_then(|fields| fields.get("message")).and_then(Value::as_str).unwrap_or_default().to_owned()
    };
    let worded = |range: &craft::ui::text::RangeAlert| message(Alert::range(tl!("PhotoCraft"), range, &env));
    let raised = message(alert);
    if filter == "filter.noise.reduceNoise" {
        // Strength is the only field with a smaller range. Leave how it accepts typed values alone.
        let mut strength = craft::ui::text::RangeAlert::new(0.0, 0.0, 0.0..=10.0);
        if raised == worded(&strength) {
            strength.whole = true;
            return Alert::range(title, &strength, &env);
        }
    }
    Alert::new(title, if raised == worded(&with_unit) { worded(&plain) } else { raised })
}

/// [`is_pixel_param`] for `key` of `command`. Some commands use those names for relative values:
/// Tree's and Picture Frame's `size` (a fraction of the canvas, an ornament scale) and Lens
/// Correction's perspective `horizontal` / `vertical` (-100..100), and Lighting Effects' light
/// `radius` (a fraction of the canvas). Scaled by the proxy factor,
/// their preview drew a quarter-size tree and a quarter of the perspective (#2063).
fn is_pixel_param_of(command: &str, key: &str) -> bool {
    is_pixel_param(key)
        && !matches!(
            (command, key),
            ("filter.render.tree" | "filter.render.pictureFrame", "size")
                | ("filter.lensCorrection", "horizontal" | "vertical")
                | ("filter.render.lightingEffects", "radius")
        )
}

/// Filters whose features have a fixed size in document pixels that no dialog parameter scales:
/// per-pixel noise and dots (Add Noise, Diffuse, Mezzotint, Fibers, and Dust & Scratches, whose
/// specks a proxy averages away — so the preview would show nothing removed at all, #3265 — while
/// its radius stays in document pixels), pixel kernels and scan lines
/// (Custom, Reduce Noise, De-Interlace, Trace Contour's one-pixel lines), fixed lengths and
/// widths (Ripple, Oil Paint, Wind's streaks, Extrude's depth, Flame's length, width and
/// interval) and Tree, whose branches are built from 6 px segments. On a reduced proxy those
/// features come out k times too large (or a different tree grows), so these preview at full
/// resolution: what the preview shows is what OK applies, as in Photoshop (#2063).
///
/// Sharpen, Sharpen More, Sharpen Edges, Find Edges, Emboss and Despeckle use fixed one-pixel
/// kernels with no size parameter, so a proxy changes their look: edges average away, making
/// the sharpening and edge detection invisible. These must preview at full resolution (#3929).
///
/// Wave adds up its generators' shifts, so neighbouring pixels can sample places far apart. A reduced
/// copy averages away that detail, and its preview would differ from what OK writes (#32440).
///
/// Content-Aware Fill searches for matching patches, and the matches found on a reduced copy
/// differ from those found at full size, so its preview would not show what OK writes (#6530).
///
/// Color Decontaminate takes its colours from the pixels the layer mask fully reveals. A strip of them that is one or
/// two pixels wide is missing from a reduced mask, and the preview would show another colour or none (#27187).
const FULL_RESOLUTION_PREVIEW: &[&str] = &[
    // Color Settings changes no pixels: a reduced proxy would only blur the canvas (#14230).
    "edit.colorSettings",
    "filter.distort.ripple",
    "filter.distort.zigZag",
    "filter.distort.wave",
    "filter.stylize.diffuse",
    "filter.stylize.oilPaint",
    // The lines between the tiles are 2 px wide at every size (#32164).
    "filter.stylize.tiles",
    "filter.render.flame",
    "filter.render.fibers",
    "filter.pixelate.mezzotint",
    "filter.noise.addNoise",
    "filter.noise.dustAndScratches",
    "filter.noise.reduceNoise",
    "filter.other.custom",
    "filter.video.deInterlace",
    "filter.stylize.traceContour",
    "filter.stylize.wind",
    "filter.stylize.extrude",
    "filter.render.tree",
    "filter.sharpen.sharpen",
    "filter.sharpen.sharpenMore",
    "filter.sharpen.sharpenEdges",
    "filter.stylize.findEdges",
    "filter.stylize.emboss",
    "filter.noise.despeckle",
    "edit.contentAwareFill",
    "layer.matting.colorDecontaminate",
    // Effect distances and sizes are in document pixels, and the reduced proxy does not scale them: at k = 4 a 6 px
    // shadow would preview 24 px away (#14674).
    GLOBAL_LIGHT,
    SCALE_EFFECTS,
];

/// Whether `command` with `params` previews at full resolution: [`FULL_RESOLUTION_PREVIEW`], every
/// Filter Gallery filter (its strokes, grain and textures are sized in pixels; the settings are
/// abstract levels, not lengths) and the dithered colour-mode conversions (Indexed Color, Bitmap).
fn full_resolution_preview(command: &str, params: &Value) -> bool {
    let choice = |key: &str| params.get(key).and_then(Value::as_str);
    FULL_RESOLUTION_PREVIEW.contains(&command)
        || (command == "filter.distort.displace" && params["__mockupSurface"] == true)
        || command.starts_with("filter.gallery.")
        || (command == "image.mode.indexedColor" && choice("dither") != Some("none"))
        || (command == "image.mode.bitmap" && !matches!(choice("method"), Some("threshold" | "threshold50")))
}

/// The filter a New Filter Layer command adds (`layer.newFilterLayer.blur.gaussianBlur` is
/// `filter.blur.gaussianBlur`), whose rows and preview rules its dialog follows (#11408); any other
/// command as it is.
fn filter_of(command: &str) -> std::borrow::Cow<'_, str> {
    match command.strip_prefix(photocraft_engine::filter_layer::NEW_PREFIX) {
        Some(filter) => std::borrow::Cow::Owned(format!("filter.{filter}")),
        None => std::borrow::Cow::Borrowed(command),
    }
}

/// Proxy factor for a live preview of `command` with `params`, given the document's reduced factor
/// `k`: 1 for [`full_resolution_preview`] commands, otherwise the largest factor up to `k` at which
/// no pixel-sized parameter, divided by it, drops below the command's minimum. A clamped value
/// would change the feature size: Pointillize's 5 px cells at k = 4 became the 3 px minimum, i.e.
/// 12 px cells in the preview (#2063).
pub fn preview_factor(command: &str, params: &Value, k: u32) -> u32 {
    planned_factor(command, params, k, true)
}

/// [`preview_factor`], where `exact_cells` is false on a path that cannot afford a full-size preview: Crystallize
/// (and Color Halftone, for its radius) then keeps the factor it was given when its cell size has no divisor above 1, and the cells are rounded as
/// they scale, instead of falling back to the full-size copy (#27718).
fn planned_factor(command: &str, params: &Value, k: u32, exact_cells: bool) -> u32 {
    // A filter layer's parameters are nested (`params`), and the proxy would keep the radii of
    // the document's other filter layers in document pixels: full resolution.
    if command == photocraft_engine::filter_layer::SET {
        return 1;
    }
    let filter = filter_of(command);
    let command = filter.as_ref();
    if k <= 1 || full_resolution_preview(command, params) {
        return 1;
    }
    // A plug-in's pixel lengths are the params its manifest marks `"unit": "px"` (#7524).
    if command == photocraft_engine::plugin_cmds::RUN {
        return photocraft_engine::plugin_cmds::preview_factor(params, k);
    }
    let Some(spec) = photocraft_engine::commands::find(command) else { return k };
    let k = Param::parse_list(spec.params).into_iter().fold(k, |k, p| match p.kind {
        ParamKind::Range { min, .. } if min > 0.0 && is_pixel_param_of(command, &p.key) => match params.get(&p.key).and_then(Value::as_f64) {
            Some(v) if v.is_finite() => k.min((v / min).floor().clamp(1.0, f64::from(k)) as u32),
            _ => k,
        },
        _ => k,
    });
    // Minimum and Maximum measure the radius in whole pixels (Squareness rounds it, Roundness
    // floors it, and 0 is the identity), so at k = 4 a typed 1.5 px became 0.375 = 0 proxy px and
    // the preview showed the untouched document while OK applied a real effect (#10474). Keep at
    // least one proxy pixel of radius, and the largest k whose whole-pixel proxy radius, scaled
    // back, is within 1 px of the one OK applies: Squareness at 6 px and k = 4 rounds 1.5 to 2 proxy
    // px (8 px), and Roundness's disc reaches floor(1.5) = 1 proxy px along an axis (4 px).
    // A large radius still previews on a proxy: at full size Roundness costs O(radius) per pixel.
    if matches!(command, "filter.other.minimum" | "filter.other.maximum") {
        let Some(r) = params.get("radius").and_then(Value::as_f64).filter(|r| r.is_finite()) else { return k };
        let r = r.clamp(0.2, 500.0);
        let whole: fn(f64) -> f64 = if params.get("preserve").and_then(Value::as_str) == Some("roundness") { f64::floor } else { f64::round };
        return rounded_radius_factor(r, k, whole);
    }
    // A new Color Halftone call rounds its radius to a whole number (a fraction of exactly one half is left as given), so
    // 13 px at k = 3 (4.333) would run as 4 proxy px = 12 px. Take the largest factor that divides the rounded radius into
    // a whole proxy radius of at least 4, which the engine leaves alone; a half keeps full size. Where full size is too
    // slow (`exact_cells` false), a half or a radius with no such factor keeps an approximate reduced preview.
    if command == "filter.pixelate.colorHalftone" {
        let Some(r) = params.get("maxRadius").and_then(Value::as_f64).filter(|r| r.is_finite()) else { return k };
        let radius = r.round().clamp(4.0, 127.0) as u32;
        let exact = if r.fract().abs() == 0.5 { 1 } else { (1..=k).rev().find(|d| radius.is_multiple_of(*d) && radius / d >= 4).unwrap_or(1) };
        return if exact > 1 || exact_cells { exact } else { k };
    }
    // Mosaic and Crystallize (#27718) round their cells to whole pixels: 10 px cells at k = 4 became
    // 3 proxy px = 12 px. Divide the cell size evenly instead.
    // Crystallize runs a stored size out of 3 to 300 as the closest one: divide that size, not the stored one.
    match params.get("cellSize").and_then(Value::as_f64) {
        Some(v) if command == "filter.pixelate.crystallize" && !v.is_nan() => {
            let cell = crystallize_cell(v) as u32;
            // The reduced copy has cells of at least 3 px too, also for a stored size out of range.
            let k = k.min(cell / 3);
            match (1..=k).rev().find(|d| cell.is_multiple_of(*d)) {
                Some(d) if d > 1 || exact_cells => d,
                // No divisor above 1 (a prime size): an approximate reduced preview, not the full-size one.
                _ => k,
            }
        }
        Some(v) if command == "filter.pixelate.mosaic" && v.is_finite() && v >= 1.0 => {
            let cell = v.round().min(f64::from(u32::MAX)) as u32;
            (1..=k).rev().find(|d| cell.is_multiple_of(*d)).unwrap_or(1)
        }
        _ => k,
    }
}

/// The whole size Crystallize runs a cell size of `v` as: the nearest, from 3 to 300 (#27718).
fn crystallize_cell(v: f64) -> f64 {
    v.round().clamp(3.0, 300.0)
}

fn rounded_radius_factor(radius: f64, k: u32, whole: fn(f64) -> f64) -> u32 {
    let full = whole(radius);
    (1..=k)
        .rev()
        .find(|&factor| {
            let factor = f64::from(factor);
            factor <= radius.floor() && (whole(radius / factor) * factor - full).abs() <= 1.0
        })
        .unwrap_or(1)
}

/// Match Median's engine radius on an ordinary raster preview at its final zoom limit.
pub(crate) fn median_preview_factor(params: &Value, k: u32) -> u32 {
    let k = preview_factor("filter.noise.median", params, k);
    let radius = params.get("radius").map_or(Some(1.0), Value::as_f64);
    let Some(radius) = radius.filter(|r| r.is_finite()) else { return k };
    rounded_radius_factor(radius.clamp(1.0, 500.0), k, |radius| f64::from((radius as f32).clamp(1.0, 500.0).round()))
}

/// Commands outside `filter.*` that get the schema dialog *with* live preview.
pub const PREVIEWED: &[&str] = &[
    "image.adjustments.colorLookup",
    SHADOWS_HIGHLIGHTS,
    "image.adjustments.replaceColor",
    MATCH_COLOR,
    HDR_TONING,
    "image.mode.indexedColor",
    // The pending table shows on the canvas, as Photoshop's Preview does (#14368).
    "image.mode.colorTable",
    "image.mode.bitmap",
    "image.mode.duotone",
    "layer.matting.defringe",
    "layer.matting.colorDecontaminate",
    "layer.layerStyle.scaleEffects",
    // The preview runs the command on the preview copy: effects that use Global Light follow it (#14674).
    GLOBAL_LIGHT,
    "type.warpText",
    // The preview shows the image through the chosen profile, as Photoshop's Preview does.
    "edit.assignProfile",
    "edit.convertToProfile",
    // Previewed from the session's history (`canvas::filter_preview`), at full size (#8230).
    "edit.fade",
    // Layer › Round Corners… (#9820): the rounded path, rendered at full size like Warp Text.
    "shape.roundCorners",
    // The pending working RGB shows on an untagged document (#14230, [`color_settings_preview`]).
    "edit.colorSettings",
];

/// Whether the dialog of `command` offers the Preview box and a live preview.
pub(crate) fn previews(command: &str) -> bool {
    command.starts_with("filter.")
        || command.starts_with(photocraft_engine::filter_layer::NEW_PREFIX)
        || command == "plugin.run"
        || PREVIEWED.contains(&command)
}

/// Clouds and Difference Clouds with seed 0 (or none) in their values `params`: they draw new clouds
/// on every run (#11338), so no preview could show what OK draws. Their dialog shows none until a
/// seed is chosen, as option (a) in the issue thread settled.
fn draws_new_clouds(command: &str, params: impl FnOnce() -> Value) -> bool {
    matches!(command, "filter.render.clouds" | "filter.render.differenceClouds") && params().get("seed").and_then(Value::as_f64).is_none_or(|seed| seed == 0.0)
}

/// Whether the open Convert to Profile dialog currently asks to preview the active document.
/// Read the live checkbox, since a worker result may arrive late or remain while OK commits.
pub(crate) fn convert_profile_previewing(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.get::<HostedParamDialog>().is_some_and(|dialog| dialog.key() == Some("edit.convertToProfile") && dialog.is_previewing())
}

/// Whether the menu item `command` runs at once instead of opening its dialog: Render › Clouds and Difference
/// Clouds draw with a new random seed, as in the reference application (#26503). Their dialog stays for a smart
/// filter's editor, Actions steps and Record Again, which edit a seed ([`has_dialog`]).
pub fn menu_runs_at_once(command: &str) -> bool {
    matches!(command, "filter.render.clouds" | "filter.render.differenceClouds")
}

/// Whether `command` opens a schema dialog.
pub fn has_dialog(command: &str) -> bool {
    // The Filter Gallery has its own full-window dialog (gallery_ui).
    if command == "filter.filterGallery" {
        return false;
    }
    (command.starts_with("filter.")
        // A new filter layer asks for its filter's parameters (#11408).
        || command.starts_with(photocraft_engine::filter_layer::NEW_PREFIX)
        || command.starts_with("select.modify.")
        || PREVIEWED.contains(&command)
        || matches!(
            command,
            "image.trim"
                // Rotate Canvas has no preview, as in the reference application (#14462).
                | "image.rotation.arbitrary"
                | "view.proofSetup"
                | "layer.layerStyle.globalLight"
                | "edit.definePattern"
                | "select.convertToShape"
                | "layer.new.artboardFromLayers"
        ))
        && photocraft_engine::commands::find(command).is_some_and(|c| !Param::parse_list(c.params).is_empty())
}

/// Draws the seed that the preview and OK of a gallery filter with a random pattern share (#28820, #28862).
fn draw_gallery_seed(command: &str, fields: &mut DialogFields) {
    if photocraft_engine::gallery_cmds::draws_new_pattern(command) {
        fields.set(photocraft_engine::filters_ext::DRAWN_SEED, FieldValue::Json(json!(photocraft_engine::filters_ext::fresh_seed())));
    }
}

/// Whether a result of the dialog `key` is this family's: any engine command is run with the
/// dialog's values. The family is listed after every family with its own handler.
pub(crate) fn owns(key: &str) -> bool {
    key == "filter.mockup.settings" || photocraft_engine::commands::find(key).is_some()
}

/// The byte offsets of the `:doc` markers of `spec`: parameters that name an open document.
fn document_marks(spec: &str) -> Vec<usize> {
    spec.match_indices(":doc").map(|(at, _)| at).filter(|at| !spec[at + 4..].starts_with(|c: char| c.is_alphanumeric())).collect()
}

/// The keys of `spec`'s document parameters (one of the open documents, stored as its index).
fn document_keys(spec: &str) -> Vec<String> {
    document_marks(spec)
        .into_iter()
        .filter_map(|at| {
            let head = spec[..at].trim_end().strip_suffix('"')?;
            let start = head.rfind('"')?;
            Some(head[start + 1..].to_owned())
        })
        .collect()
}

/// `spec` with each document parameter as free text, so the framework's parser keeps its row, its
/// place and its label.
fn documents_as_text(spec: &str) -> String {
    let mut out = String::with_capacity(spec.len());
    let mut last = 0;
    for at in document_marks(spec) {
        out.push_str(&spec[last..at]);
        out.push_str(":text");
        last = at + 4;
    }
    out.push_str(&spec[last..]);
    out
}

/// Whether a remembered value of `key` would override what the open document supplies: those rows
/// opt out of remembering so the document's value wins.
fn document_derived(command: &str, key: &str) -> bool {
    matches!(
        (command, key),
        ("image.rotation.arbitrary", "angle" | "direction")
            | ("layer.layerStyle.globalLight", "angle" | "altitude")
            | ("edit.definePattern", "name")
            | ("layer.new.artboardFromLayers", "name" | "preset" | "width" | "height")
    ) || command == "type.warpText"
        || command == "view.proofSetup"
}

/// The parameter of `type.warpText` that removes Faux Bold with the warp. It is no row of the dialog (#32432).
const REMOVE_FAUX_BOLD: &str = "removeFauxBold";

const PATTERN_FILL_CREATE: &str = photocraft_engine::pattern_fill_cmds::CREATE;

/// The layer properties that the fill step editor must preserve.
const FILL_LAYER_PROPERTIES: [&str; 5] = ["name", "labelColor", "mode", "opacity", "clipped"];

/// The values of a recorded step that `command`'s form has no row for but its answer must keep:
/// New Artboard from Layers hides Background and Color, and a step recorded with another
/// background still makes that artboard. A Convert to Frame step can name the layer it converts. Equalize's editor asks
/// only for its scope, so the layer and the mask or channel target a step names stay with it (#30381). An imported Flame
/// step hides the recorded descriptor it is saved back from, and a seed the Arrangement row can't show (see
/// [`flame_seed_as_arrangement`]); a seed that row shows is not kept, so an edited Arrangement applies, and a kept seed
/// gives way to an edited Arrangement too ([`add_hidden_values`]). A Pattern Fill step keeps the layer properties it
/// recorded. A Warp Text step that removed Faux Bold holds it in the editor's own fields, [`open_recorded_warp_text`].
pub(crate) fn hidden_values(command: &str, recorded: &Value) -> Map<String, Value> {
    if command == crate::equalize_ui::COMMAND {
        return ["layer", "target"]
            .into_iter()
            .filter_map(|key| recorded.get(key).filter(|value| !value.is_null()).map(|value| (key.to_owned(), value.clone())))
            .collect();
    }
    let hidden: &[&str] = match command {
        "layer.new.artboardFromLayers" => &["background", "color"],
        "layer.frame.convert" => &["layer"],
        "filter.render.flame" => &[photocraft_engine::atn_cmds::FLAME_SOURCE],
        PATTERN_FILL_CREATE | "layer.newFillLayer.solidColor" => &FILL_LAYER_PROPERTIES,
        _ => &[],
    };
    let mut kept: Map<String, Value> = hidden.iter().filter_map(|key| recorded.get(*key).map(|value| ((*key).to_owned(), value.clone()))).collect();
    if command == FLAME
        && let Some(seed) = recorded.get("seed").filter(|seed| !seed.is_null())
        && flame_recorded_arrangement(recorded).is_none()
    {
        // The command runs a step that names a seed on that seed, so it is kept only when the row can't stand for it.
        kept.insert("seed".into(), seed.clone());
        kept.insert(FLAME_OPENED_ARRANGEMENT.into(), json!(flame_opened_arrangement(recorded)));
    }
    kept
}

pub(crate) const FLAME: &str = "filter.render.flame";

/// The key under which [`hidden_values`] notes the Arrangement a recorded Flame step's editor opened on, beside the
/// seed it keeps. [`add_hidden_values`] reads it and never adds it to an answer.
const FLAME_OPENED_ARRANGEMENT: &str = "openedArrangement";

/// The Arrangement a recorded Flame step names that the row can show: its value rounded, from 1 to 100.
fn flame_named_arrangement(recorded: &Value) -> Option<f64> {
    recorded.get("arrangement").and_then(Value::as_f64).map(f64::round).filter(|n| (1.0..=100.0).contains(n))
}

/// The Arrangement a recorded Flame step's editor opens on: the one the step names ([`flame_named_arrangement`]), else
/// the row's default of 1, which [`open_flame_seed_as_arrangement`] sets for a step that keeps a seed.
fn flame_opened_arrangement(recorded: &Value) -> f64 {
    flame_named_arrangement(recorded).unwrap_or(1.0)
}

/// The Arrangement row's value for a recorded Flame step's `seed`: the seed plus one, for a whole seed from 0 to 99.
/// `None` for any other seed, which the row can't show.
fn flame_seed_as_arrangement(seed: &Value) -> Option<u32> {
    let n = seed.as_f64().filter(|n| n.fract() == 0.0 && (0.0..100.0).contains(n))?;
    Some(n as u32 + 1)
}

/// The Arrangement a recorded Flame step opens with in place of its seed: `None` when the step names an arrangement
/// itself, has no seed, or has one the row can't show.
pub(crate) fn flame_recorded_arrangement(recorded: &Value) -> Option<u32> {
    let object = recorded.as_object().filter(|object| !object.contains_key("arrangement"))?;
    flame_seed_as_arrangement(object.get("seed")?)
}

/// Turn a recorded Flame step's seed into the Arrangement the dialog shows, so opening the step and confirming it
/// unchanged keeps the picture it drew (#30279). A step that keeps its seed because the row can't show it, and names no
/// Arrangement the row accepts, opens on Arrangement 1 rather than on the one the dialog remembers, so the opened
/// Arrangement is the one [`hidden_values`] records and an unchanged confirmation keeps the seed.
pub(crate) fn open_flame_seed_as_arrangement(command: &str, values: &mut Value) {
    if command != FLAME {
        return;
    }
    if let Some(arrangement) = flame_recorded_arrangement(values) {
        if let Some(object) = values.as_object_mut() {
            object.remove("seed");
            object.insert("arrangement".into(), json!(arrangement));
        }
    } else if values.get("seed").is_some_and(|seed| !seed.is_null())
        && flame_named_arrangement(values).is_none()
        && let Some(object) = values.as_object_mut()
    {
        object.insert("arrangement".into(), json!(1));
    }
}

/// Add the `hidden` values to the editor's answer `params`, unless the answer already has the key. A Flame step's
/// hidden seed is added only while the answer's Arrangement is the one the editor opened on: the command draws a step
/// that names a seed from that seed, so an Arrangement the user changed replaces the seed instead of being ignored.
pub(crate) fn add_hidden_values(params: &mut Value, hidden: &Map<String, Value>) {
    if let Some(object) = params.as_object_mut() {
        let answered = object.get("arrangement").and_then(Value::as_f64).map_or(1.0, f64::round);
        let edited = hidden.get(FLAME_OPENED_ARRANGEMENT).and_then(Value::as_f64).is_some_and(|opened| opened != answered);
        for (key, value) in hidden {
            if key == FLAME_OPENED_ARRANGEMENT || (edited && key == "seed") {
                continue;
            }
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
}

/// OK with Style None removes the warp only, and Faux Bold stays (#32432).
fn keep_faux_bold_without_a_style(warp_text: &mut Map<String, Value>) {
    if warp_text.get("style").and_then(Value::as_str) == Some("none") {
        warp_text.remove(REMOVE_FAUX_BOLD);
    }
}

/// Warp Text's dialog values `map` as OK runs them: Style None keeps Faux Bold. Other commands' values stay as they are.
fn warp_text_params(command: &str, map: &mut Map<String, Value>) {
    if command == "type.warpText" {
        keep_faux_bold_without_a_style(map);
    }
}

/// The commands whose dialog reopens with the values of the last successful run, also a run from an action, a script
/// or the control channel, as the reference does for Auto-Blend Layers (#14209), De-Interlace (#28012), Displace (#29517),
/// Pinch (#31643), Ripple (#31800), Spherize (#32056), Twirl (#32310), Shear (#31935), ZigZag (#32482), Fibers (#29846),
/// Lens Flare (#30718), Wave (#32453), Wind (#32465), Extrude (#29822), Pointillize (#31661), Tiles (#32176) and
/// Mezzotint (#30880). A dialog run remembers its values itself on OK.
const STICKY_RUNS: &[&str] = &[
    "edit.autoBlendLayers",
    "filter.video.deInterlace",
    "filter.distort.displace",
    "filter.distort.pinch",
    "filter.distort.ripple",
    "filter.distort.spherize",
    "filter.distort.twirl",
    "filter.distort.wave",
    "filter.render.lensFlare",
    "filter.render.fibers",
    "filter.distort.zigZag",
    "filter.distort.shear",
    "filter.stylize.wind",
    "filter.stylize.extrude",
    "filter.pixelate.pointillize",
    "filter.stylize.tiles",
    "filter.pixelate.mezzotint",
    super::stroke_ui::COMMAND,
];

/// Commands of [`STICKY_RUNS`] whose dialog keeps its own seed after a run: only their settings follow (#32465,
/// #29822, #31661, #32176, #30880). Pointillize's and Tiles' colours have no field in their dialogs.
const SEED_NOT_REMEMBERED: &[&str] =
    &["filter.stylize.wind", "filter.stylize.extrude", "filter.pixelate.pointillize", "filter.stylize.tiles", "filter.pixelate.mezzotint"];

/// Remembers, for the next opening of their dialog, the values the runs journaled from `from` on passed (#14209): only
/// the keys a run passed that its dialog shows and remembers change, so a run that omits a value keeps the remembered
/// one. A failed run journals nothing, and a dialog's Cancel runs nothing, so neither stores anything. The session tells
/// of a new run of Crystallize or of a filter in [`STICKY_RUNS`] itself, as the journal lacks one inside a Conditional
/// (#27720, #28012); each is taken once, after the journal's runs. Make Work Path's tolerance is taken the same way (#29307).
pub(crate) fn remember_runs(app: &mut PhotocraftApp, from: usize) {
    let runs: Vec<(String, Value)> =
        app.session.journal.get(from..).unwrap_or_default().iter().filter(|(id, _)| STICKY_RUNS.contains(&id.as_str())).cloned().collect();
    let filters = std::iter::once("filter.pixelate.crystallize").chain(STICKY_RUNS.iter().copied().filter(|id| id.starts_with("filter.")));
    let taken: Vec<(String, Value)> = filters.filter_map(|id| app.session.take_filter_run(id).map(|p| (id.to_owned(), p))).collect();
    for (command, passed) in runs.into_iter().chain(taken) {
        remember_run(app, &command, &passed);
    }
    // Make Work Path's tolerance is told by the session too: a step inside an action or a Conditional has no journal
    // entry when the command ends, and the last run in execution order is the one it keeps (#29307).
    if let Some(tolerance) = app.session.take_work_path_tolerance() {
        crate::canvas_tool_menu::pen_dialogs::remember_work_path(app.ctx(), tolerance);
    }
}

/// Merges the values `passed` to `command` into its dialog's remembered values. A number is stored as the dialog's row can
/// hold it: a Range value is limited to the row's bounds, and a non-finite number or a whole-number float beyond the i64 range is not stored. Shear's
/// Amount is not stored when the run passed a `points` curve.
fn remember_run(app: &mut PhotocraftApp, command: &str, passed: &Value) {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let (Some(spec), Some(passed)) = (photocraft_engine::commands::find(command), passed.as_object()) else { return };
    let key = SaveKey::named(super::params::memory_scope(command));
    let ctx = app.ctx().clone();
    let mut fields = saved_value::<Option<DialogFields>>(&ctx, &key).unwrap_or_default();
    if command == super::stroke_ui::COMMAND {
        // Only Width follows a scripted Stroke. Match the whole pixels used by the engine's stroke_width.
        if let Some(width) = passed.get("width").and_then(Value::as_f64) {
            fields.set("width", width.clamp(1.0, 250.0).ceil());
            set_saved_value(&ctx, &key, Some(fields));
        }
        return;
    }
    if command == "filter.pixelate.crystallize" {
        // Only the size follows, as the filter used it, and never the seed (#27720).
        if let Some(size) = passed.get("cellSize")
            && let Some(photocraft_algo::FilterParams::Crystallize { cell_size, .. }) =
                photocraft_engine::filters::params_for(command, &json!({ "cellSize": size }))
        {
            fields.set("cellSize", f64::from(cell_size));
            set_saved_value(&ctx, &key, Some(fields));
        }
        return;
    }
    // Extrude draws with a size of 2 to 255 and a depth of 1 to 255 whatever a script passed: the dialog remembers what ran.
    let mut passed = passed.clone();
    photocraft_engine::render_cmds::current_flame_values(command, &mut passed);
    if command == "filter.stylize.extrude"
        && let Some(photocraft_algo::FilterParams::Extrude { size, depth, .. }) =
            photocraft_engine::filters::params_for(command, &Value::Object(passed.clone()))
    {
        for (key, ran) in [("size", size), ("depth", depth)] {
            if passed.get(key).is_some_and(Value::is_number) {
                passed.insert(key.into(), json!(f64::from(ran)));
            }
        }
    }
    // Shear draws the curve of `points` when a run passes one, and reads Amount only without it.
    let shear_curve = command == "filter.distort.shear" && shear_points_used(&passed);
    let mut changed = false;
    let keeps_seed = SEED_NOT_REMEMBERED.contains(&command);
    for param in params(app, command, spec.params).iter().filter(|p| p.is_remembered() && !(keeps_seed && p.key == "seed")) {
        if shear_curve && param.key == "amount" {
            continue;
        }
        let Some(v) = passed.get(&param.key) else { continue };
        let value = match &param.kind {
            ParamKind::Bool { .. } => v.as_bool().map(FieldValue::Bool),
            ParamKind::Int { .. } => grid_cell(v).map(FieldValue::Int),
            // The engine runs a Wave value outside the dialog's range clamped, and Lens Flare's centre can lie outside the
            // image (#30718). The dialog drops a remembered number its row does not accept, so the run's own limit is stored.
            ParamKind::Range { min, max, .. } if min <= max => v.as_f64().filter(|n| n.is_finite()).map(|n| FieldValue::Number(n.clamp(*min, *max))),
            ParamKind::Range { .. } => None,
            ParamKind::Custom(_) if command == "filter.distort.zigZag" => {
                zigzag_bounds(&param.key).and_then(|(min, max)| v.as_f64().filter(|n| n.is_finite()).map(|n| FieldValue::Number(zigzag_whole(n, min, max))))
            }
            ParamKind::Choice { .. } | ParamKind::Radio { .. } => v.as_str().map(|s| FieldValue::Text(s.to_owned())),
            _ => None,
        };
        if let Some(value) = value {
            let remembered_key = if command == super::auto_blend_ui::COMMAND && param.key == super::auto_blend_ui::METHOD {
                super::auto_blend_ui::LAST
            } else {
                param.key.as_str()
            };
            fields.set(remembered_key.to_owned(), value);
            changed = true;
        }
    }
    if changed {
        set_saved_value::<Option<DialogFields>>(&ctx, &key, Some(fields));
    }
}

const REDUCE_NOISE: &str = "filter.noise.reduceNoise";
const COLOR_NOISE: &str = "reduceColorNoise";

/// Whether `command`'s dialog shows its colour amount disabled for the open document: Reduce Noise on a Grayscale one.
fn color_noise_disabled(app: &PhotocraftApp, command: &str) -> bool {
    command == REDUCE_NOISE && app.session.active().is_some_and(|s| s.doc.mode == photocraft_doc::ColorMode::Grayscale)
}

/// `value` as the Reduce Color Noise amount the engine's own row takes, `None` when it is not a valid one.
fn color_noise_amount(value: &Value) -> Option<FieldValue> {
    let spec = photocraft_engine::commands::find(REDUCE_NOISE)?;
    field_for(&Param::parse_list(spec.params).into_iter().find(|p| p.key == COLOR_NOISE)?, value)
}

/// The Reduce Color Noise amount the engine's row opens with.
fn default_color_noise() -> Option<FieldValue> {
    let spec = photocraft_engine::commands::find(REDUCE_NOISE)?;
    Param::parse_list(spec.params).into_iter().find(|p| p.key == COLOR_NOISE)?.kind.default_value()
}

/// The valid Reduce Color Noise amount the last confirmed dialog saved. The Grayscale row is a custom one, which the
/// framework neither opens with a saved value nor saves, so the ordinary dialog opens its field with this one: the
/// run OK sends, Last Filter reuses and Reset keeps is the colour document's amount, not the schema default.
fn remembered_color_noise(app: &PhotocraftApp) -> Option<FieldValue> {
    let key = SaveKey::named(super::params::memory_scope(REDUCE_NOISE));
    let saved = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &key)?;
    color_noise_amount(&json!(saved.number(COLOR_NOISE)?))
}

/// A recorded Reduce Noise step's own Reduce Color Noise amount goes into its editor's disabled Grayscale row, which
/// refuses values set from outside, so the editor's answer (Record Again, a paused playback), also after Reset, runs as
/// the step does. A negative amount, which the engine runs as zero, goes in as zero; for a step without an amount the
/// engine takes, the row holds the default.
pub(crate) fn seed_recorded_color_noise(app: &mut PhotocraftApp, dialog: DialogId, command: &str, values: &Value) {
    if !color_noise_disabled(app, command) {
        return;
    }
    let recorded = values.get(COLOR_NOISE).and_then(Value::as_f64).and_then(|amount| color_noise_amount(&json!(amount.max(0.0))));
    let own = recorded.or_else(default_color_noise);
    if let (Some(amount), Some(form)) = (own, app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(dialog)) {
        form.set_field(COLOR_NOISE, amount);
    }
}

/// Frame from Layers' rows: a Name that asks for a name while empty (#30566) and plain pixel
/// fields without sliders (#17323).
fn frame_from_layers_row(command: &str, p: Param) -> Param {
    if command != "layer.new.frameFromLayers" {
        return p;
    }
    match p.key.as_str() {
        "name" => p.hint(tl!("Enter a frame name")),
        "width" | "height" => Param::new(p.key, p.label, ParamKind::int(Some(1), Some(300_000), 100)).unit(UnitKind::Pixels),
        _ => p,
    }
}

/// The rows of `command`'s dialog for the parameter notation `spec`: the framework's parse of it,
/// then the app's rows (documents, angle dials, units, the rows only the open document can fill).
pub(crate) fn params(app: &mut PhotocraftApp, command: &str, spec: &str) -> Vec<Param> {
    fn reduce_color_noise_row(app: &PhotocraftApp, command: &str, p: Param) -> Param {
        if color_noise_disabled(app, command)
            && p.key == COLOR_NOISE
            && let ParamKind::Range { min, max, default, .. } = p.kind
        {
            use craft::ui::contract::Props as _;
            use craft::ui::form::{SliderField, SliderFieldLayout};

            // This disabled custom row is blank. The framework saves no custom row, so the dialog opens with the last
            // confirmed amount in its field ([`remembered_color_noise`]) and OK keeps it saved ([`finish`]).
            let label = p.label;
            return Param::custom(p.key, label.clone(), move |ui, fields, _| {
                let value = fields.number(COLOR_NOISE).unwrap_or(default);
                SliderField::new(label.clone(), Bind::given(value), min..=max)
                    .layout(SliderFieldLayout::Inline)
                    .enabled(false)
                    .blank_when_disabled()
                    .show(ui)
                    .edit
                    .response
            })
            .opens_with(default)
            .disabled();
        }
        p
    }

    fn reduce_noise_tooltip(command: &str, p: Param) -> Param {
        match (command, p.key.as_str()) {
            ("filter.noise.reduceNoise", "strength") => p.tooltip(tl!("Increase Strength to smooth grain. Higher values can soften fine details.")),
            ("filter.noise.reduceNoise", "removeJpegArtifact") => {
                p.tooltip(tl!("Reduce the block edges left by JPEG compression and the halos along them. Halos around edges inside a block stay unchanged."))
            }
            _ => p,
        }
    }

    fn distort_access_key(command: &str, p: Param) -> Param {
        match (command, p.key.as_str()) {
            ("filter.distort.ripple", "amount") | ("filter.distort.twirl", "angle") => p.access_key('A'),
            ("filter.distort.ripple", "size") => p.access_key('S'),
            _ => p,
        }
    }

    fn oil_paint_lighting_row(command: &str, p: Param) -> Param {
        if command == "filter.stylize.oilPaint" && matches!(p.key.as_str(), "angle" | "shine") { p.enabled_when("lighting", true) } else { p }
    }

    fn wave_limit_row(command: &str, p: Param) -> Param {
        if command != "filter.distort.wave" {
            return p;
        }
        // Only an edit moves the opposite endpoint. Preserve equal values and stored reversed pairs.
        fn follow(fields: &mut DialogFields, edited: &str, other: &str, step: f64) {
            if let (Some(value), Some(limit)) = (fields.number(edited), fields.number(other))
                && (value - limit) * step > 0.0
            {
                fields.set(other, FieldValue::Number((value + step).clamp(1.0, 999.0)));
            }
        }
        match p.key.as_str() {
            "wavelengthMin" => p.on_change(|f| follow(f, "wavelengthMin", "wavelengthMax", 1.0)),
            "wavelengthMax" => p.on_change(|f| follow(f, "wavelengthMax", "wavelengthMin", -1.0)),
            "amplitudeMin" => p.on_change(|f| follow(f, "amplitudeMin", "amplitudeMax", 1.0)),
            "amplitudeMax" => p.on_change(|f| follow(f, "amplitudeMax", "amplitudeMin", -1.0)),
            _ => p,
        }
    }
    let opened = command;
    let filter = filter_of(command);
    let command = filter.as_ref();
    // Read after the filter layer prefix is stripped, so a Zig Zag filter layer's editor keeps its access keys.
    let zigzag = command == "filter.distort.zigZag";
    let documents = document_keys(spec);
    let names: Vec<String> = app.session.documents().iter().map(|d| d.doc.name.clone()).collect();
    let allowed = (command == "edit.assignProfile").then(|| {
        let mut listed = Map::new();
        assign_profile_defaults(app, &mut listed);
        listed.get("__profiles").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>()
    });
    // Assign Profile opens on the document's own profile (#14233): a profile the menu does not list is added as an entry.
    let own_profile = (command == "edit.assignProfile").then(|| assign_profile_open(app)).flatten();
    let installed = photocraft_engine::installed_profiles::installed();
    let mut list: Vec<Param> = Param::parse_list(&documents_as_text(spec))
        .into_iter()
        // Optional parameters the generic dialog can't express keep their defaults.
        .filter(|p| {
            // This answer belongs to the confirmation, never a remembered form setting.
            if command == CONVERT_PROFILE && p.key == "adjustmentLayers" {
                return false;
            }
            // The question before the dialog answers this one (#32432).
            if command == "type.warpText" && p.key == REMOVE_FAUX_BOLD {
                return false;
            }
            // These optional profile sources belong to scripting and the batch chooser. The
            // generic form cannot express an absent path/XML/boolean and would send invalid defaults.
            if command == photocraft_engine::lens_cmds::LENS && matches!(p.key.as_str(), "profilePath" | "profileXml" | "matchBestProfile") {
                return false;
            }
            if command == "layer.new.artboardFromLayers" && matches!(p.key.as_str(), "background" | "color") {
                return false;
            }
            // The new layer's properties come from the menu's own New Layer form. This editor has no row that holds
            // a name, a label colour or a blend mode, and would send a number for each.
            if matches!(command, PATTERN_FILL_CREATE | "layer.newFillLayer.solidColor") && FILL_LAYER_PROPERTIES.contains(&p.key.as_str()) {
                return false;
            }
            // The library shape of a recorded action or a smart filter. The form would send zeros for it (#31907).
            if command == rows::SHAPE_BLUR && rows::LIBRARY_SHAPE_KEYS.contains(&p.key.as_str()) {
                return false;
            }
            // Flame's dialog shows Arrangement (1..=100) instead of Seed; the command keeps seed for recorded steps (#30279).
            if command == "filter.render.flame" && p.key == "seed" {
                return false;
            }
            !(matches!(
                command,
                "edit.fade" | "edit.findAndReplaceText" | "edit.defineBrushPreset" | "edit.defineCustomShape" | "edit.autoAlignLayers" | "edit.autoBlendLayers"
            ) && matches!(p.key.as_str(), "reference" | "path"))
        })
        .map(|mut p| {
            // Edit › Fade's Mode is the blend list with the modes the document can't fade with greyed (#13852).
            if command == super::fade_modes::COMMAND && p.key == "mode" {
                return super::fade_modes::param(app, p.label);
            }
            // Edit › Fade's Opacity takes whole percents, read as the reference application reads them (#13811).
            if command == super::fade_modes::COMMAND && p.key == "opacity" {
                return super::fade_opacity::param(p.label);
            }
            if documents.contains(&p.key) {
                let mut options = vec![("-1".to_owned(), Label::from(tl!("None").to_string()))];
                options.extend(names.iter().enumerate().map(|(i, name)| (i.to_string(), Label::from(name.clone()))));
                return Param::new(p.key, p.label, ParamKind::choice(options, Some("-1".into()))).not_remembered();
            }
            p = angle_row(command, p);
            p = oil_paint_lighting_row(command, p);
            // Convert to Frame's rows in Record Again: the menu dialog's Name text (#29647) and its
            // 4 to 32000 px fields that read `in`, `cm` and `%` (#17323, #17324, #20578).
            if command == "layer.frame.convert"
                && let Some(row) = crate::menus::frame_convert_row(app, None, &p.key)
            {
                return row;
            }
            p = frame_from_layers_row(command, p);
            // The naming form opens ready to replace its fixed UI suggestion. Scripting
            // defaults and name validation remain the engine's existing behavior.
            if command == "edit.defineCustomShape" && p.key == "name" {
                p = Param::new(p.key, p.label, ParamKind::text("Shape 1")).select_on_focus();
            }
            if command == "layer.new.artboardFromLayers" && p.key == "name" {
                p = p.select_on_focus();
            }
            // Artboard from Layers' Width and Height take 4 to 32000 px; a value typed outside is
            // clamped when the field is left (#14577).
            if command == "layer.new.artboardFromLayers" && matches!(p.key.as_str(), "width" | "height") {
                use photocraft_engine::artboard_cmds::{FROM_LAYERS_MAX, FROM_LAYERS_MIN};
                p = Param::new(p.key, p.label, ParamKind::int(Some(FROM_LAYERS_MIN), Some(FROM_LAYERS_MAX), 0));
            }
            // Artboard from Layers' Preset menu: Custom, then the artboard presets (#14575).
            if command == artboard_from_layers_preset::COMMAND && p.key == artboard_from_layers_preset::KEY {
                return artboard_from_layers_preset::row(p.label).not_remembered();
            }
            if command == SCALE_EFFECTS && p.key == "scale" {
                return scale_effects_row(p);
            }
            p = reduce_color_noise_row(app, command, p);
            p = range_unit(command, p);
            p = wave_limit_row(command, p);
            round_corners_default(command, &mut p);
            filter_slider_scale(command, &mut p);
            color_halftone_angle_range(command, &mut p);
            if let ParamKind::Choice { options, .. } = &mut p.kind {
                // The profile menus also list the profiles installed in the system, by description.
                options.extend(rows::installed_choices(command, &p.key, &installed).into_iter().map(|(path, description)| (path, Label::from(description))));
                // Assign Profile: only what the document's colour mode can take (#4951).
                if p.key == "profile"
                    && let Some(allowed) = &allowed
                {
                    assign_profile_restrict(options, allowed, own_profile.as_ref());
                }
                // The 32-bit Assign Profile dialog shows the untagged choice, but does not take it.
                // The same disabled option also refuses saved or control-channel picks without changing the engine.
                if command == "edit.assignProfile"
                    && p.key == "profile"
                    && app.session.active().is_some_and(|st| st.doc.depth == photocraft_color::SampleType::F32)
                {
                    p = p.disabled_options(["none".to_owned()]);
                }
                if command == "type.warpText" && p.key == "style" {
                    p = p.caption_icon(IconId::new("text_warp"));
                }
                p = rows::separate_installed(command, p);
            }
            p = trim_based_on(app, command, p);
            p = warp_text_row(app, command, p);
            // Find What / Change To stop at 255 characters (#18269).
            if command == "edit.findAndReplaceText" && matches!(p.key.as_str(), "find" | "replace") {
                p = p.max_chars(255);
            }
            // Never retain document ids, free-form paths or raw JSON in the remembered values.
            if matches!(p.kind, ParamKind::Text { .. }) {
                p = p.not_remembered();
            }
            // The document's own profile wins over the one last confirmed in another document (#14233).
            if document_derived(command, &p.key) || assign_profile_row_follows_document(app, command, &p.key) {
                p = p.not_remembered();
            }
            // Global Light's Altitude takes whole degrees, as its Angle does (#14980). Expand grows by whole pixels, so
            // its slider stops on them (#26983).
            if (command == "layer.layerStyle.globalLight" && p.key == "altitude") || (command == "select.modify.expand" && p.key == "radius") {
                p = p.decimals(0);
            }
            p = radial_blur_amount_row(command, p);
            p = wave_slider_row(command, p);
            p = crystallize_size_row(command, p);
            p = path_blur_strobe_row(command, p);
            // Filter layers keep their existing precision when created or reopened (#32034).
            p = match (opened, p.key.as_str()) {
                ("filter.sharpen.smartSharpen", "amount" | "reduceNoise") => p.decimals(0),
                ("filter.sharpen.smartSharpen", "radius") => p.decimals(1).typed_decimals(1),
                _ => p,
            };
            p = match (command == "filter.distort.zigZag", p.key.as_str()) {
                (true, "amount") => zigzag_number_row(p, zigzag.then_some('A')),
                (true, "ridges") => zigzag_number_row(p, zigzag.then_some('R')),
                (true, "style") if zigzag => p.access_key('S'),
                _ => p,
            };
            if command == "filter.noise.reduceNoise" && REDUCE_NOISE_SLIDERS.contains(&p.key.as_str()) {
                p = p.decimals(0).whole_only_inline_range();
            }
            if command == "filter.stylize.tiles" && TILES_SLIDERS.contains(&p.key.as_str()) {
                p = p.decimals(0);
            }
            p = unsharp_mask_whole_row(command, p);
            // Gaussian Blur takes tenths of a pixel (its command runs 0.1 to 1000), not whole pixels (#21811).
            if command == "filter.blur.gaussianBlur" && p.key == "radius" {
                // A typed value rounds to them. Snapped to the step instead, 2.55 went down to 2.5 (#30276).
                p = p.decimals(GAUSSIAN_BLUR_RADIUS_DECIMALS).typed_decimals(GAUSSIAN_BLUR_RADIUS_DECIMALS as usize);
            }
            if command == "filter.noise.addNoise" && p.key == "amount" {
                // Hundredths are stored and typed, while Up, Down, the wheel and a label scrub still move by a whole percent (a key lands on the next whole one).
                p = p.decimals(2).arrow_step(1.0).typed_decimals(2);
            }
            p = feather_radius_row(command, p);
            if command == "image.rotation.arbitrary" && p.key == "angle" {
                p = p.decimals(ARBITRARY_ANGLE_DECIMALS);
            }
            if command == "image.adjustments.hdrToning" {
                p = match p.key.as_str() {
                    "radius" => p.truncated_range_display(0),
                    "strength" => p.truncated_range_display(2),
                    _ => p,
                };
            }
            p = defringe_width_tooltip(command, p);
            p = reduce_noise_tooltip(command, p);
            p = distort_access_key(command, p);
            name_feather_row(command, &mut p);
            if p.key == "seed" && matches!(p.kind, ParamKind::Int { .. }) {
                p = p.randomize();
            }
            // Install Plug-in…: pick the .wasm file instead of typing its path (#7531).
            if command == "plugin.install" && p.key == "path" {
                p = p.browse(PathKind::open_file(&["wasm"]));
            }
            p
        })
        // Match Color's Luminance, Color Intensity and Fade take whole numbers and alert past their range (#25778).
        .map(|p| super::match_color_amounts::row(command, &p).unwrap_or(p))
        .map(|p| if command == "filter.distort.pinch" && p.key == "amount" { p.access_key('A') } else { p })
        .map(|p| if command == "filter.pixelate.pointillize" && p.key == "cellSize" { p.access_key('C') } else { p })
        .collect();
    // Proof Setup's profile menu names what each entry stands for, in groups (#27936).
    if command == "view.proofSetup"
        && let Some(p) = list.iter_mut().find(|p| p.key == "profile")
    {
        let kept = proof_setup_kept(app).and_then(|(id, label)| rows::proof_kept_entry(&id, &label, &installed));
        *p = rows::proof_profile_row(p.clone(), proof_leading(app, &installed), kept, &installed);
    }
    if command == crate::bitmap_dialog::COMMAND {
        list = crate::bitmap_dialog::params(app);
    }
    if command == "image.mode.colorTable" {
        list.extend(crate::color_table_ui::rows(app));
    }
    // Convert to Shape offers only Tolerance; the remaining options are for command callers.
    if command == "select.convertToShape" {
        list.retain(|p| p.key == "tolerance");
    }
    // Trim: the Based on radios and the Trim away sides in two rows (#26682).
    if command == trim_dialog::COMMAND {
        list = trim_dialog::rows(list);
    }
    // Rotate Canvas: one row of its own, without the Interpolation row (#14462).
    if command == super::rotate_canvas_ui::COMMAND {
        list = super::rotate_canvas_ui::params();
    }
    // Auto-Align Layers: the Projection and Lens Correction groups and the text block (#14196).
    if command == super::auto_align_ui::COMMAND {
        list = super::auto_align_ui::params(app);
    }
    // Color Settings: the reference dialog's four groups with its captions and profile names (#14227).
    if command == color_settings_presets::COMMAND {
        // Its profile menus get the same separator before the installed profiles as every other profile menu (#9851).
        list = super::color_settings_dialog::rows(app).into_iter().map(|p| rows::separate_installed(command, p)).collect();
    }
    if command == "edit.defineCustomShape" {
        // The preview shows what OK stores: the path targeted in the Paths panel, if any (#14285).
        list.insert(0, custom_shape_preview_row(app, crate::menus::targeted_custom_shape_path(app).as_deref()));
    }
    rows::custom_rows(app, command, &mut list);
    // Rasterizing smart objects is asked after OK instead (#14265); the command keeps the parameter for callers. A
    // recorded step's value travels in the dialog's captured state instead (`convert_profile_smart_alert::keep_recorded`).
    if command == CONVERT_PROFILE {
        list.retain(|param| param.key != "rasterizePlaced");
    }
    // Proof Setup: Black Point Compensation has no meaning with the absolute intent, so it is greyed and unchecked (#27942).
    if command == "view.proofSetup" {
        for param in &mut list {
            if param.key == "bpc" {
                *param = param.clone().enabled_when_in("intent", ["perceptual", "relative", "saturation"]).disabled_value(false);
            }
        }
    }
    // Shadows/Highlights: the reference dialog's compact and expanded forms, labels and units (#26567).
    if command == super::shadows_highlights_dialog::COMMAND {
        list = super::shadows_highlights_dialog::rows(list);
    }
    if command == CONVERT_PROFILE && convert_profile_option_state(app).is_some() {
        for param in &mut list {
            if param.key == "dither" {
                if let ParamKind::Bool { default, .. } = &mut param.kind {
                    *default = true;
                }
                *param = param.clone().enabled_when(CONVERT_DITHER_ENABLED, true);
            } else if param.key == "flatten" {
                *param = param.clone().enabled_when(CONVERT_FLATTEN_ENABLED, true).disabled_value(false);
            }
        }
    }
    list
}

/// Warp Text's rows below Style take input only with a style; with None they are greyed and their numbers empty, as in
/// the reference application (#32425).
fn greyed_without_warp_style(list: Vec<Param>) -> Vec<Param> {
    let styles: Vec<String> = match list.iter().find(|p| p.key == warp_text_styles::KEY).map(|p| &p.kind) {
        Some(ParamKind::Choice { options, .. }) => options.iter().map(|(id, _)| id.clone()).filter(|id| id != "none").collect(),
        _ => return list,
    };
    list.into_iter()
        .map(|p| if p.key == warp_text_styles::KEY { p } else { p.enabled_when_in(warp_text_styles::KEY, styles.iter().cloned()).blank_when_disabled() })
        .collect()
}

/// The read-only shape swatch beside Name, shared by the Edit menu and Pen path dialog. Not a full-width row: one of
/// those fills its whole line, so Name would wrap under it.
pub(crate) fn custom_shape_preview_row(app: &PhotocraftApp, spec: Option<&str>) -> Param {
    use craft::ui::contract::Show as _;
    use craft::ui::display::{Picture, PictureSize};
    use craft::ui::list::ThumbSize;
    use std::hash::{Hash, Hasher};

    let path = app.session.active().and_then(|st| photocraft_engine::edit_menu_cmds::custom_shape_path(&st.doc, st.active_layer, spec).ok());
    let image = std::sync::Arc::new(custom_shape_image(path.as_ref()));
    let mut key = std::collections::hash_map::DefaultHasher::new();
    image.pixels.hash(&mut key);
    let key = key.finish();
    Param::custom("__shapePreview", Label::Empty, move |ui, _, _| {
        let render = || image.as_ref().clone();
        Picture::new(tl!("Shape preview"), key, render).extent(PictureSize::Sample(ThumbSize::Large)).checker(false).show(ui)
    })
    .beside_next()
    .not_remembered()
}

/// White fill on an opaque black square. The existing shape rasterizer keeps the aspect
/// ratio, centres the shape, folds holes and implicitly closes open subpaths.
pub(crate) fn custom_shape_image(path: Option<&photocraft_doc::vector::Path>) -> egui::ColorImage {
    const SIDE: u32 = 64;
    let black = || egui::ColorImage::filled([SIDE as usize, SIDE as usize], egui::Color32::BLACK);
    let Some(path) = path else { return black() };
    let Some((x0, y0, x1, y1)) = path.control_bounds() else { return black() };
    if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) || x1 <= x0 || y1 <= y0 || !path.subpaths.iter().any(|sub| sub.knots.len() > 1) {
        return black();
    }
    let coverage = photocraft_engine::presets::shapes::thumbnail(path, SIDE);
    // Raster preparation may yield no coverage. Keep the image's fixed dimensions in that
    // case too, rather than passing mismatched dimensions and pixels to ColorImage::new.
    let mut image = black();
    for (pixel, value) in image.pixels.iter_mut().zip(coverage) {
        *pixel = egui::Color32::from_gray((value.clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    image
}

/// Scale Layer Effects' row, as in Photoshop (#14996): a whole-percent field whose arrow opens a linear slider over
/// the range, where the schema's range row would draw an always-shown logarithmic slider for 1..1000.
fn scale_effects_row(p: Param) -> Param {
    let ParamKind::Range { min, max, default, .. } = p.kind else { return p };
    let label = p.label;
    Param::custom("scale", label.clone(), move |ui, fields, _| {
        let value = fields.number("scale").unwrap_or(default);
        let codec = NumberCodec::new(Env::of(ui).units().reader(None), 0);
        let shown = NumberField::new(label.clone(), Bind::given(Some(value)))
            .codec(codec)
            .range(min..=max)
            .step(1.0)
            .commit_decimals(0)
            .unit("%")
            .popup_slider(min..=max)
            .show(ui);
        if let Some(v) = shown.edit.value().copied().flatten() {
            fields.set("scale", v.round());
        }
        shown.edit.response
    })
    .opens_with(default)
}

/// The values `command`'s dialog opens with before the remembered ones: the open document's, the
/// session's and the captured editing target. Each is the dialog's own opening state, so the Alt
/// reset restores them too (through [`reset_values`]).
pub(crate) fn fields(app: &PhotocraftApp, command: &str, params: &[Param]) -> DialogFields {
    let mut fields = DialogFields::new();
    overlay(params, &command_defaults(app, command, params), &mut fields);
    if command == CONVERT_PROFILE
        && let Some((dither, flatten)) = convert_profile_option_state(app)
    {
        // Enable conditions compare FieldValue variants, not their JSON equivalents.
        fields.set(CONVERT_DITHER_ENABLED, FieldValue::Bool(dither));
        fields.set(CONVERT_FLATTEN_ENABLED, FieldValue::Bool(flatten));
    }
    // Replace Color starts from the foreground colour.
    if command == rows::REPLACE_COLOR {
        let fg = app.session.tools.foreground;
        fields.set("color", FieldValue::Color([fg[0], fg[1], fg[2]]));
    }
    if let Some(target) = captured_target(app, command, false) {
        fields.set("target", FieldValue::Json(target));
    }
    if command == rows::LENS_BLUR {
        rows::lens_blur_channels(app, &mut fields);
    }
    if command == crate::bitmap_dialog::COMMAND {
        crate::bitmap_dialog::defaults(app, &mut fields);
    }
    if command == super::rotate_canvas_ui::COMMAND {
        super::rotate_canvas_ui::open_values(&mut fields);
    }
    if command == super::shadows_highlights_dialog::COMMAND {
        super::shadows_highlights_dialog::open_values(app.ctx(), &mut fields);
    }
    fields
}

const DUOTONE: &str = "image.mode.duotone";

/// The Duotone type of the open document, one per ink count; None when it is not a Duotone document.
fn document_duotone_type(app: &PhotocraftApp) -> Option<&'static str> {
    let doc = &app.session.active()?.doc;
    let duotone = doc.duotone.as_ref().filter(|_| doc.mode == photocraft_color::ColorMode::Duotone)?;
    ["monotone", "duotone", "tritone", "quadtone"].get(duotone.inks.len().checked_sub(1)?).copied()
}

/// Command-specific open defaults (ruler straighten, warp from layer, …), as JSON by parameter key.
fn command_defaults(app: &PhotocraftApp, command: &str, params: &[Param]) -> Map<String, Value> {
    let mut map = Map::new();
    if command == "image.rotation.arbitrary" {
        straighten_defaults(app, &mut map);
        // #14465: the reference dialog offers no interpolation choice, and the dialog has no row
        // for it (#14462): it sends none, so the command resamples as Preferences › General ›
        // Image Interpolation says on every run.
    }
    if command == "type.warpText" {
        warp_defaults(app, &mut map);
    }
    if command == "edit.assignProfile"
        && let Some(open) = assign_profile_open(app)
    {
        map.insert("profile".into(), json!(open.id));
    }
    if command == DUOTONE
        && let Some(kind) = document_duotone_type(app)
    {
        map.insert("type".into(), json!(kind));
    }
    // Photoshop's Pattern Name dialog starts from the name the pattern would get anyway.
    if command == "edit.definePattern" {
        map.insert("name".into(), json!(photocraft_engine::pattern_cmds::default_name(&app.session)));
    }
    // Define Brush Preset starts from the name the brush would get: the document's, or "Sampled Brush N" for an
    // Untitled document (#14278).
    if command == "edit.defineBrushPreset" {
        let name = photocraft_engine::edit_menu_cmds::brush_default_name(&app.session);
        map.insert("name".into(), json!(super::brush_preset_dialog::capped_define_name(&app.session.tools.presets, name)));
    }
    // The reference application's Artboard from Layers opens at the next Artboard N and the
    // selected layers' size every time, never a remembered size; past the field's 32000 px
    // range, 0 keeps the bounds.
    if command == "layer.new.artboardFromLayers"
        && let Some((name, [w, h])) = photocraft_engine::artboard_cmds::from_layers_defaults(&app.session)
    {
        let max = photocraft_engine::artboard_cmds::FROM_LAYERS_MAX;
        let fits = w <= max && h <= max;
        map.insert("name".into(), json!(name));
        map.insert("width".into(), json!(if fits { w } else { 0 }));
        map.insert("height".into(), json!(if fits { h } else { 0 }));
    }
    // Define Custom Shape defines the path targeted in the Paths panel; the dialog has no row for it.
    if command == "edit.defineCustomShape"
        && let Some(path) = crate::menus::targeted_custom_shape_path(app)
    {
        map.insert("path".into(), json!(path));
    }
    if command == "layer.layerStyle.globalLight" {
        global_light_defaults(app, &mut map);
    }
    if command == "view.proofSetup" {
        proof_setup_defaults(app, &mut map);
    }
    if command == "edit.colorSettings"
        && let Ok(Value::Object(current)) = serde_json::to_value(&app.session.color().settings)
    {
        map.extend(current.into_iter().filter(|(key, _)| params.iter().any(|p| p.key == *key)));
    }
    map
}

/// Only the measured source modes get new UI defaults/greying. A group is not a flat layer.
fn convert_profile_option_state(app: &PhotocraftApp) -> Option<(bool, bool)> {
    use photocraft_color::{ColorMode, SampleType};
    let doc = &app.session.active()?.doc;
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) {
        return None;
    }
    let dither = doc.depth == SampleType::U8 && doc.mode != ColorMode::Indexed;
    let flat = doc.layers.len() == 1 && doc.layers.first().is_some_and(|layer| layer.children().is_none());
    Some((dither, !flat))
}

/// The editing target the dialog captures when it opens, as the command's `target` parameter: the
/// targeted filter mask or layer mask, else the selected colour channels. A spec dialog (a plug-in,
/// a frame) takes a colour target only for several channels.
fn captured_target(app: &PhotocraftApp, command: &str, spec_dialog: bool) -> Option<Value> {
    let follows = photocraft_engine::channel_cmds::follows_target(command);
    if app.filter_mask_targeted() && photocraft_engine::channel_cmds::follows_filter_mask(command) && (follows || spec_dialog) {
        Some(json!("filterMask"))
    } else if app.layer_mask_targeted() && follows {
        Some(json!("mask"))
    } else if follows || spec_dialog {
        photocraft_engine::color_channels::selected(&app.session).filter(|c| !spec_dialog || c.len() > 1).map(|c| c.params())
    } else {
        None
    }
}

/// A grid cell: a whole number, also when written as a decimal (`5.0`, as imported actions store it).
fn grid_cell(value: &Value) -> Option<i64> {
    // A float beyond the i64 range would saturate in the cast to a number the run never used. `i64::MAX as f64` is 2^63.
    value.as_i64().or_else(|| value.as_f64().filter(|f| f.fract() == 0.0 && *f >= i64::MIN as f64 && *f < i64::MAX as f64).map(|f| f as i64))
}

/// Whether the engine's Shear takes the curve of `passed` and so never reads its `amount`: a `points` list with a
/// point it can read.
fn shear_points_used(passed: &Map<String, Value>) -> bool {
    passed.get("points").and_then(Value::as_array).is_some_and(|list| list.iter().any(|point| serde_json::from_value::<[f32; 2]>(point.clone()).is_ok()))
}

/// `value` as the field of `param`, when the row can hold it.
pub(crate) fn field_for(param: &Param, value: &Value) -> Option<FieldValue> {
    let field = match &param.kind {
        ParamKind::Color { .. } => FieldValue::Color(crate::color_picker_ui::parse_hex(value.as_str()?)?),
        ParamKind::Bool { .. } => FieldValue::Bool(value.as_bool()?),
        ParamKind::Int { .. } => FieldValue::Int(value.as_i64()?),
        ParamKind::Range { .. } | ParamKind::Number { .. } | ParamKind::Angle { .. } | ParamKind::OptionalNumber { .. } => FieldValue::Number(value.as_f64()?),
        ParamKind::Choice { .. } | ParamKind::Radio { .. } | ParamKind::Text { .. } | ParamKind::Pattern { .. } => {
            FieldValue::Text(value.as_str().map(str::to_owned).or_else(|| value.as_i64().map(|i| i.to_string()))?)
        }
        ParamKind::Grid { .. } => FieldValue::Grid(value.as_array()?.iter().map(grid_cell).collect::<Option<Vec<_>>>()?),
        ParamKind::Point { .. } => {
            let point = value.as_array()?;
            FieldValue::Point([point.first()?.as_f64()?, point.get(1)?.as_f64()?])
        }
        _ => FieldValue::Json(value.clone()),
    };
    param.accepts(&param.key, &field).then_some(field)
}

/// Writes the JSON `values` into `fields`: a key with a row as that row's field, any other key
/// (a plug-in id, the formatting a warp edits) as it is, so it reaches the command.
pub(crate) fn overlay(params: &[Param], values: &Map<String, Value>, fields: &mut DialogFields) {
    for (key, value) in values {
        let field = match params.iter().find(|p| p.key == *key) {
            Some(param) => field_for(param, value),
            None => Some(FieldValue::Json(value.clone())),
        };
        if let Some(field) = field {
            fields.set(key.clone(), field);
        }
    }
}

/// The values Alt+Cancel restores: the schema defaults, then the command's own defaults, never the
/// last-used values.
fn reset_values(command: &str, params: &[Param], opening: &DialogFields) -> DialogFields {
    let mut reset = DialogFields::new();
    for p in params {
        if let Some(value) = p.kind.default_value() {
            reset.set(p.key.clone(), value);
        }
    }
    if command == rows::REPLACE_COLOR {
        rows::store_replace_color_defaults_whole(&mut reset);
    }
    for (key, value) in opening.iter() {
        reset.set(key, value.clone());
    }
    reset
}

// Explicit defaults belong to the dialog, independently of OK, Cancel and the older last-OK memory.
const SHADOWS_DEFAULTS: &str = "photocraft.shadows_highlights_defaults";
/// Set among the values while the Reset target differs from the opening, so Reset stays available when the rows are back
/// at their opening values. `params_of` drops `__` keys, so no command sees it.
const SHADOWS_RESET_MARK: &str = "__shadowsResetChanged";

/// The settings of `fields` that Save as defaults keeps and an opening takes back: those the dialog library remembers,
/// and Color and Midtone, whose custom rows it leaves out.
fn shadows_settings(params: &[Param], fields: &DialogFields) -> DialogFields {
    let mut values = ParamDialog::remembered(params, fields);
    super::shadows_highlights_dialog::copy_signed(fields, &mut values);
    values
}

fn apply_shadows_defaults(ctx: &egui::Context, params: &[Param], fields: &mut DialogFields) {
    if let Some(saved) = MemoryStage::peek_saved::<Option<DialogFields>>(ctx, &SaveKey::new(SHADOWS_DEFAULTS)) {
        for (key, value) in shadows_settings(params, &saved).iter() {
            fields.set(key, value.clone());
        }
    }
}

/// Only the ten schema rows participate. In particular, the editing target stays with this opening. A save or clear takes
/// [`SHADOWS_RESET_MARK`] from `reset_target` in the same edit: the build never writes the values, which the dialog's Undo
/// history would record as an edit of its own.
fn shadows_defaults_row(params: Vec<Param>, reset_target: impl Fn(&egui::Context) -> DialogFields + Send + Sync + 'static) -> Param {
    use craft::ui::buttons::Button;
    use craft::ui::runtime::memory::set_saved_value;

    Param::custom("__shadowsDefaults", Label::Empty, move |ui, fields, _| {
        let shift = ui.input(|i| i.modifiers.shift);
        let label = if shift { tl!("Reset defaults") } else { tl!("Save as defaults") };
        let button = Button::new(label).show(ui);
        if button.clicked() {
            let saved = if shift {
                for param in &params {
                    if let Some(value) = param.kind.default_value() {
                        fields.set(param.key.clone(), value);
                    }
                }
                None
            } else {
                Some(shadows_settings(&params, fields))
            };
            set_saved_value(ui.ctx(), &SaveKey::new(SHADOWS_DEFAULTS), saved);
            match reset_target(ui.ctx()).get(SHADOWS_RESET_MARK) {
                Some(mark) => fields.set(SHADOWS_RESET_MARK, mark.clone()),
                None => {
                    fields.remove(SHADOWS_RESET_MARK);
                }
            }
        }
        button.response
    })
    .full_width()
    .not_remembered()
}

/// The filters whose Reset goes back to the values the dialog opened with, as in the reference application (#30274, #31918): the
/// last confirmed ones, or those of the smart filter.
const RESETS_TO_OPENING: &[&str] = &[
    "filter.blur.gaussianBlur",
    rows::LENS_BLUR,
    rows::SHAPE_BLUR,
    "filter.distort.polarCoordinates",
    "filter.distort.ripple",
    "filter.distort.shear",
    "filter.distort.spherize",
    "filter.distort.twirl",
    "filter.noise.median",
    "filter.noise.reduceNoise",
    "filter.other.highPass",
    "filter.other.hsbHsl",
    "filter.other.maximum",
    "filter.other.minimum",
    "filter.other.offset",
    "filter.pixelate.mezzotint",
    emboss_angle::COMMAND,
    "filter.stylize.traceContour",
    "layer.matting.colorDecontaminate",
];

/// Fade's Opacity and Mode, what its Reset decides on.
type FadeKey = (Option<f64>, Option<FieldValue>);

fn fade_key(fields: &DialogFields) -> FadeKey {
    (fields.number("opacity"), fields.get("mode").cloned())
}

/// The Opacity and Mode Edit › Fade opens with: the last confirmed Fade's (the dialog remembers its values on OK, not
/// on Cancel), else the defaults in `reset` (#13812).
fn fade_opening(app: &PhotocraftApp, command: &str, reset: &DialogFields) -> FadeKey {
    let key = SaveKey::named(super::params::memory_scope(command));
    let saved = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &key);
    let (opacity, mode) = fade_key(reset);
    match saved {
        Some(saved) => (saved.number("opacity").or(opacity), saved.get("mode").cloned().or(mode)),
        None => (opacity, mode),
    }
}

/// Keeps the Opacity of a confirmed Fade for the next opening: its row is a custom one (#13811), which the framework's
/// memory does not save, so it goes into the dialog's saved values beside the Mode it does (#13812).
fn remember_fade_opacity(ctx: &egui::Context, fields: &DialogFields) {
    use craft::ui::runtime::memory::{saved_value, set_saved_value};
    let Some(opacity) = fields.number("opacity") else { return };
    let key = SaveKey::named(super::params::memory_scope(super::fade_modes::COMMAND));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    saved.set("opacity", opacity);
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

/// The angle between -90 and 90 degrees of the same line. A blur direction has no front or back, so half a turn changes
/// nothing. Both ends stay as they are (#31150).
fn line_angle(degrees: f64) -> f64 {
    let half_turns = if degrees.abs() > 90.0 { ((degrees.abs() - 90.0) / 180.0).ceil().copysign(degrees) } else { 0.0 };
    degrees - half_turns * 180.0
}

/// Motion Blur runs with the folded angle.
fn fold_line_angle(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if filter_of(command) == MOTION_BLUR
        && let Some(angle) = fields.number("angle")
    {
        params.insert("angle".into(), json!(line_angle(angle)));
    }
}

/// Keeps Motion Blur's Angle for the next opening as OK ran it, not as it was typed (#31150).
fn remember_line_angle(ctx: &egui::Context, command: &str) {
    use craft::ui::runtime::memory::{saved_value, set_saved_value};
    let key = SaveKey::named(super::params::memory_scope(command));
    let Some(mut saved) = saved_value::<Option<DialogFields>>(ctx, &key) else { return };
    let Some(angle) = saved.number("angle") else { return };
    saved.set("angle", line_angle(angle));
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

const CUSTOM_FILTER: &str = "filter.other.custom";
const CUSTOM_KERNEL: &str = "kernel";

/// Keeps the matrix of a confirmed Custom filter beside its Scale and Offset.
fn remember_custom_kernel(ctx: &egui::Context, fields: &DialogFields) {
    use craft::ui::runtime::memory::{saved_value, set_saved_value};
    let Some(kernel) = fields.get(CUSTOM_KERNEL) else { return };
    let key = SaveKey::named(super::params::memory_scope(CUSTOM_FILTER));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    saved.set(CUSTOM_KERNEL, kernel.clone());
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

/// Remembers a successful dialog's choices. A custom row is omitted when the form replaces the saved fields, so a
/// Grayscale OK keeps the colour document's Reduce Color Noise value without discarding changes to the other rows.
fn remember_keeping_color_noise(app: &PhotocraftApp, ctx: &egui::Context, cmd: &str, result: &ParamResult, captured: &Value) {
    let held_color_noise = color_noise_disabled(app, cmd).then(|| saved_field(ctx, cmd, COLOR_NOISE));
    remember_successful_dialog_options(ctx, cmd, result, captured);
    if let Some(before) = held_color_noise {
        restore_field(ctx, cmd, COLOR_NOISE, before);
    }
}

/// Remembers successful dialog choices in the same order as the generic form and Fade-specific memories.
fn remember_successful_dialog_options(ctx: &egui::Context, command: &str, result: &ParamResult, captured: &Value) {
    if command == "edit.assignProfile" {
        remember_assign_profile(ctx, result, captured);
    } else if command == "image.applyImage" {
        // A disabled Preserve Transparency row sends false, while its preference belongs to the next enabled open.
        crate::dialogs::blend_options::remember_blending(ctx, result);
    } else {
        result.remember(ctx);
    }
    if command == MATCH_COLOR && result.fields.contains(MATCH_COLOR_SELECTIONS) {
        remember_match_color_selections(ctx, &result.fields);
    }
    if command == DUOTONE {
        // Opened on a Duotone document it has no remember key, but a Grayscale one still opens at the last confirmed type.
        let key = SaveKey::named(super::params::memory_scope(command));
        craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(ctx, &key, Some(result.fields.clone()));
    }
    if command == super::fade_modes::COMMAND {
        remember_fade_opacity(ctx, &result.fields);
    }
    if emboss_angle::draws(&filter_of(command)) {
        emboss_angle::remember(ctx, command, &result.fields);
    }
    if is_zigzag(command) {
        remember_zigzag_numbers(ctx, command, &result.fields);
    }
    if command == MATCH_COLOR {
        super::match_color_amounts::remember(ctx, &result.fields);
    }
    if filter_of(command) == MOTION_BLUR {
        remember_line_angle(ctx, command);
    }
    if command == CUSTOM_FILTER {
        remember_custom_kernel(ctx, &result.fields);
    }
    if command == "file.automate.batch" {
        crate::menus::view_cmds::dialogs::batch_format_confirmed(ctx, &result.fields);
    }
}

/// A recorded Shape Blur or Lens Blur step opens through [`open_smart_edit`], on its own values and with no remember key, so
/// that Reset gives those values back (#31918, #30691). Its OK is a use of the dialog all the same: the menu dialog opens on it
/// next, as it does after any other recorded step. The values are saved as the dialog would, through the rows of the
/// menu dialog: the library shape's entry has no row there and is not kept. Other commands' steps keep theirs themselves.
fn remember_recorded_blur(app: &mut PhotocraftApp, ctx: &egui::Context, command: &str, result: &ParamResult) {
    use craft::ui::runtime::memory::set_saved_value;
    if !matches!(command, rows::SHAPE_BLUR | rows::LENS_BLUR) {
        return;
    }
    let Some(spec) = photocraft_engine::commands::find(command) else { return };
    let params = params(app, command, spec.params);
    let key = SaveKey::named(super::params::memory_scope(command));
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(ParamDialog::remembered(&params, &result.fields)));
}

pub(crate) const DIFFUSE: &str = "filter.stylize.diffuse";

/// Where Diffuse's Preview box is remembered.
const DIFFUSE_PREVIEW: &str = "photocraft.diffuse_preview";

/// The Preview box of the Diffuse dialog that closed last, by OK or Cancel.
fn diffuse_closing_preview() -> egui::Id {
    egui::Id::unique("diffuse closing preview")
}

/// Diffuse's Preview box: on until an OK stored it off. The close observer cannot tell OK from Cancel, so it only
/// notes the box; [`remember_diffuse_preview`] stores it once the confirmed filter ran.
pub(crate) fn diffuse_host(app: &PhotocraftApp, mut dialog: HostedParamDialog) -> HostedParamDialog {
    use craft::ui::runtime::memory::{SaveKey, saved_value};
    if saved_value::<Option<bool>>(app.ctx(), &SaveKey::new(DIFFUSE_PREVIEW)) == Some(false) {
        dialog = dialog.preview_off();
    }
    dialog.on_close_values(|ctx, _, preview| {
        ctx.data_mut(|data| data.insert_temp(diffuse_closing_preview(), preview));
    })
}

/// Drops the box a closed Diffuse dialog noted, so a form that notes nothing (a smart edit) cannot store it.
pub(crate) fn forget_diffuse_closing_preview(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<bool>(diffuse_closing_preview()));
}

/// Takes the box the closing Diffuse dialog noted, so it is stored once and only for the OK that follows it.
fn take_diffuse_closing_preview(ctx: &egui::Context) -> Option<bool> {
    let preview = ctx.data(|data| data.get_temp::<bool>(diffuse_closing_preview()));
    forget_diffuse_closing_preview(ctx);
    preview
}

/// Stores the box of confirmation number `serial`, unless a later confirmation that succeeded already stored its own: jobs
/// of different documents can end in another order than they were confirmed in, and the last successful OK wins.
fn store_diffuse_preview(app: &mut PhotocraftApp, serial: u64, preview: bool) {
    use craft::ui::runtime::memory::{SaveKey, set_saved_value};
    if serial > app.jobs.diffuse_stored {
        app.jobs.diffuse_stored = serial;
        set_saved_value(app.ctx(), &SaveKey::new(DIFFUSE_PREVIEW), Some(preview));
    }
}

/// The confirmed Diffuse run answered with `reply`: the dialog's Preview box is stored when the run finished. A run that
/// went to a background job waits for that job, so a job that fails or is cancelled keeps the last successful choice.
fn remember_diffuse_preview(app: &mut PhotocraftApp, reply: &Value) {
    let ctx = app.ctx().clone();
    let Some(preview) = take_diffuse_closing_preview(&ctx) else { return };
    app.jobs.diffuse_confirmed += 1;
    let serial = app.jobs.diffuse_confirmed;
    match crate::jobs_ui::pending_job(reply) {
        Some(job) => app.jobs.diffuse_previews.push((job, preview, serial)),
        None => store_diffuse_preview(app, serial, preview),
    }
}

/// A job ended: when it was a confirmed Diffuse run, its Preview box is stored only if the run was applied.
pub(crate) fn on_diffuse_job_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) {
    let Some(i) = app.jobs.diffuse_previews.iter().position(|(job, ..)| *job == e.id) else { return };
    let (_, preview, serial) = app.jobs.diffuse_previews.remove(i);
    if matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Done(_)) {
        store_diffuse_preview(app, serial, preview);
    }
}

/// What Fade's Reset remembers between the dialog's builds.
#[derive(Default)]
struct FadeResetState {
    /// The Opacity and Mode of the last build.
    last: Option<FadeKey>,
    /// Whether Reset returns to the opening values (else to `reset`).
    restores_opening: bool,
}

/// The key Fade's Reset writes along with its values, so the next build tells a Reset's change from the user's. The
/// build takes it out again; `params_of` drops `__` keys, so no command sees it.
const FADE_RESET_MARK: &str = "__fadeReset";

/// Fade's Reset once the Opacity was changed from the one it opened with: the values it opened with (the last
/// confirmed Fade's), not 100 % Normal, as the reference application does (#13812). `reset` without Opacity and Mode
/// leaves those at their opening values. A Reset after changing only the Mode wasn't measured and keeps `reset`.
///
/// Only the user's changes decide it, not a Reset's own writes (CodeRabbit on #15104). Values alone can't tell them
/// apart (an Opacity typed to 100 % after a Mode change is what Reset writes), so the Reset target carries
/// [`FADE_RESET_MARK`]: a change that arrives with it is the Reset's.
fn fade_reset(reset: &DialogFields, fields: &mut DialogFields, opening: &FadeKey, state: &Mutex<FadeResetState>) -> DialogFields {
    let by_reset = fields.remove(FADE_RESET_MARK).is_some();
    let key = fade_key(fields);
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    if state.last.as_ref() != Some(&key) {
        if !by_reset {
            state.restores_opening = key.0 != opening.0;
        }
        state.last = Some(key.clone());
    }
    let mut target = reset.clone();
    let goal = if state.restores_opening {
        target.remove("opacity");
        target.remove("mode");
        opening.clone()
    } else {
        fade_key(reset)
    };
    // Marked only when Reset changes Opacity or Mode, so a Reset with nothing to change still has nothing to change.
    if key != goal {
        target.set(FADE_RESET_MARK, FieldValue::Bool(true));
    }
    target
}

#[cfg(test)]
#[path = "fade_reset_tests.rs"]
mod fade_reset_tests;
#[cfg(test)]
#[path = "fibers_reset_tests.rs"]
mod fibers_reset_tests;
#[cfg(test)]
#[path = "frame_name_hint_tests.rs"]
mod frame_name_hint_tests;

/// What a range alert asks for.
#[derive(Clone, Copy, PartialEq)]
enum Asks {
    Integer,
    Value,
    /// A number with this many decimal places in both limits.
    Number(usize),
}

/// The number rows of the filters whose range alerts carry the filter's name and plain limits, as in the reference
/// application (#27234, #29854, #30717, #31157, #31639, #32306, #32364): the limits, and what the sentence asks for.
/// `None` keeps the form's own sentence.
fn range_rows(command: &str) -> &'static [(&'static str, [f64; 2], Option<Asks>)] {
    match command {
        MEDIAN | "layer.newFilterLayer.noise.median" => &[("radius", [1.0, 500.0], Some(Asks::Integer))],
        "filter.blur.boxBlur" => &[("radius", [1.0, 2000.0], Some(Asks::Integer))],
        "filter.blur.motionBlur" => &[("angle", [-180.0, 180.0], Some(Asks::Integer)), ("distance", [1.0, 2000.0], Some(Asks::Integer))],
        "filter.blur.shapeBlur" => &[("radius", [5.0, 1000.0], Some(Asks::Integer))],
        "filter.distort.pinch" => &[("amount", [-100.0, 100.0], Some(Asks::Value))],
        "filter.distort.ripple" => &[("amount", [-999.0, 999.0], Some(Asks::Value))],
        "filter.distort.spherize" => &[("amount", [-100.0, 100.0], Some(Asks::Value))],
        "filter.distort.twirl" => &[("angle", [-999.0, 999.0], Some(Asks::Value))],
        "filter.noise.addNoise" => &[("amount", [0.1, 400.0], Some(Asks::Number(2)))],
        "filter.render.fibers" => &[("variance", [1.0, 64.0], Some(Asks::Value)), ("strength", [1.0, 64.0], Some(Asks::Value))],
        "filter.render.lensFlare" => &[("brightness", [10.0, 300.0], Some(Asks::Value)), ("centerX", [0.0, 1.0], None), ("centerY", [0.0, 1.0], None)],
        "filter.sharpen.unsharpMask" => {
            &[("amount", [1.0, 500.0], Some(Asks::Integer)), ("radius", [0.1, 1000.0], Some(Asks::Number(1))), ("threshold", [0.0, 255.0], Some(Asks::Integer))]
        }
        _ => &[],
    }
}

/// Whether `command`'s dialog words its range alerts with [`rows_range_alert`].
pub(crate) fn words_range_alerts(command: &str) -> bool {
    !range_rows(command).is_empty()
}

/// The rows that a range alert in this pass can be about: the `edited` ones, else those that changed while the field that
/// has the keyboard had it, or the one it has just left. A typed value reaches its row while it is typed, and the alert
/// comes when the field is left.
pub(crate) fn rows_in_hand(ctx: &egui::Context, dialog: DialogId, edited: Vec<String>) -> Vec<String> {
    #[derive(Clone, Default)]
    struct Hand {
        field: Option<egui::Id>,
        rows: Vec<String>,
        /// The keyboard left the field of `rows` in the last pass.
        left: bool,
    }
    let id = egui::Id::unique(("filter range rows", dialog));
    let field = ctx.memory(|m| m.focused());
    let mut hand = ctx.data(|d| d.get_temp::<Hand>(id)).unwrap_or_default();
    if !edited.is_empty() {
        hand.rows = edited;
    } else if hand.left {
        hand.rows.clear();
    }
    hand.left = field != hand.field;
    hand.field = field;
    let rows = hand.rows.clone();
    ctx.data_mut(|d| d.insert_temp(id, hand));
    rows
}

/// The range alert of a dialog of [`range_rows`] about one of the rows `edited` ([`rows_in_hand`]). When the closest value
/// was there already no row changed, and the one at a limit is meant. `None` keeps the form's alert, also when two rows
/// could be meant.
pub(crate) fn rows_range_alert(env: &Env, command: &str, fields: &DialogFields, edited: &[String]) -> Option<craft::ui::dialog::Alert<'static>> {
    let filter = filter_of(command);
    let command = filter.as_ref();
    let number = |key: &str| fields.number(key).or_else(|| fields.int(key).map(|n| n as f64));
    let meant = |key: &str, [low, high]: [f64; 2]| {
        // Median has only Radius. A fraction can round back to the current value away from either limit.
        if command == MEDIAN {
            return true;
        }
        if edited.is_empty() { number(key).is_some_and(|n| n <= low || n >= high) } else { edited.iter().any(|row| row == key) }
    };
    let mut rows = range_rows(command).iter().filter(|(key, limits, _)| meant(key, *limits)).map(|(_, limits, asks)| (*limits, *asks));
    let (limits, asks) = rows.next()?;
    if rows.any(|row| row != (limits, asks)) {
        return None;
    }
    let words = env.words::<craft::ui::text::TextWords>();
    let (sentence, decimals) = match asks? {
        Asks::Integer => (&words.range_integer, 0),
        Asks::Value => (&words.range_value, 0),
        Asks::Number(places) => (&words.range_number, places),
    };
    let [low, high] = limits.map(|end| env.units().number_ungrouped(end, decimals..=decimals));
    let message = sentence.fill(&[("low", low.as_str()), ("high", high.as_str())]).to_string();
    let title = title_of(photocraft_engine::commands::find(command)?.label);
    Some(craft::ui::dialog::Alert::new(title, message))
}

/// The dialog's title: the command's label without its ellipsis.
pub(crate) fn title_of(label: &str) -> Label {
    Label::from(crate::i18n::t(label).trim_end_matches('…').to_string())
}

/// The texts of Feather, Smooth, Expand and Contract, not the ones made from their parameter keys (#27217, #32008,
/// #26986, #26974).
fn name_feather_row(command: &str, p: &mut Param) {
    let label = match (command, p.key.as_str()) {
        ("select.modify.feather", "radius") => tl!("Feather Radius"),
        ("select.modify.smooth", "radius") => tl!("Sample Radius"),
        ("select.modify.expand", "radius") => tl!("Expand By"),
        ("select.modify.contract", "radius") => tl!("Contract By"),
        ("select.modify.feather" | "select.modify.smooth" | "select.modify.expand" | "select.modify.contract", "applyAtCanvasBounds") => {
            tl!("Apply effect at canvas bounds")
        }
        _ => return,
    };
    p.label = Label::from(label);
}

/// The title of `command`'s dialog: [`title_of`] its label, or the dialog's own name where the reference application
/// gives it one (Arbitrary opens "Rotate Canvas", #14462).
fn dialog_title(command: &str, label: &str) -> Label {
    if command == rows::HSB_HSL {
        return Label::from(tl!("HSB/HSL Parameters"));
    }
    if command == "edit.defineCustomShape" {
        return Label::from(tl!("Shape Name"));
    }
    if command == "layer.new.artboardFromLayers" {
        return Label::from(tl!("New Artboard from Layers"));
    }
    if command == "select.modify.feather" {
        return Label::from(tl!("Feather Selection"));
    }
    if command == "select.modify.smooth" {
        return Label::from(tl!("Smooth Selection"));
    }
    if command == "select.modify.expand" {
        return Label::from(tl!("Expand Selection"));
    }
    if command == "select.modify.contract" {
        return Label::from(tl!("Contract Selection"));
    }
    if command == super::rotate_canvas_ui::COMMAND { super::rotate_canvas_ui::title() } else { title_of(label) }
}

/// The build closure of a command dialog over its values, over the active document's canvas: its droppers, the Blur
/// Gallery's pins and the preview pane's locator take presses there.
fn builder(
    app: &mut PhotocraftApp,
    command: &str,
    title: Label,
    params: Vec<Param>,
    reset: DialogFields,
    preview: bool,
    smart_edit: bool,
) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    // The form's Reset goes back to the values it opened with, also those of a smart filter, except for the ones given
    // here: Fibers gives none, so its pattern comes back too (#29844).
    let reset = if command == "filter.render.fibers" { DialogFields::new() } else { reset };
    let key = command.to_owned();
    let preview = preview && !global_light_without_document(app, command);
    // A key that Reset has no value for goes back to its opening value.
    let reset = if RESETS_TO_OPENING.contains(&command) { DialogFields::new() } else { reset };
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    // The rows with the installed profiles listed at open, and the Profiles folder change they list. This runs every
    // frame, so the folder is scanned again only after Load… (or another import) changed it.
    let listed = Mutex::new((photocraft_engine::installed_profiles::changes(), params));
    let proof_kept = if command == "view.proofSetup" { proof_setup_kept(app) } else { None };
    let fade_opened = (command == super::fade_modes::COMMAND).then(|| fade_opening(app, command, &reset));
    let fade_state = Arc::new(Mutex::new(FadeResetState::default()));
    // Displace's Reset goes back to the values it opened with alone, so no defaults are laid over them (#29516).
    let reset = if command == "filter.distort.displace" { DialogFields::new() } else { reset };
    // Bitmap's Custom Pattern row picks from the pattern library, as Edit > Fill's does (#29013).
    let patterns = (command == crate::bitmap_dialog::COMMAND).then(|| crate::panels::preset_browser::pattern_swatches(app));
    let keeps_color_noise = color_noise_disabled(app, command);
    move |fields: &mut DialogFields| {
        let mut reset = match &fade_opened {
            Some(opening) => fade_reset(&reset, fields, opening, &fade_state),
            None => reset.clone(),
        };
        // The blank Grayscale row shows no amount and takes no edit, so Reset keeps the one it holds: a recorded step's
        // editor puts it there after the dialog took its opening values.
        if keeps_color_noise && let Some(held) = fields.get(COLOR_NOISE) {
            reset.set(COLOR_NOISE, held.clone());
        }
        let params = {
            let mut listed = listed.lock().unwrap_or_else(PoisonError::into_inner);
            let changes = photocraft_engine::installed_profiles::changes();
            // Assign Profile is filtered for the active document at open. A generic refresh would
            // restore installed profiles from other colour spaces; reopen it to refresh its list.
            if listed.0 != changes && key != "edit.assignProfile" {
                listed.0 = changes;
                rows::refresh_installed(&key, &mut listed.1, proof_kept.as_ref().map(|(id, label)| (id.as_str(), label)));
            }
            listed.1.clone()
        };
        let mut params = match key.as_str() {
            "edit.colorSettings" => color_settings_greying(&params, fields),
            "filter.blurGallery.pathBlur" => path_blur_strobe_greying(&params, fields),
            warp_text_styles::COMMAND if fields.text(warp_text_styles::KEY) != Some("cylinder") => greyed_without_warp_style(params),
            warp_text_styles::COMMAND => warp_text_styles::cylinder_greying(params, fields),
            _ => params,
        };
        if key == MATCH_COLOR {
            rows::refresh_source_layer(&mut params, fields);
        }
        // A smart-filter edit stores seed 0 as it is and re-renders the fixed seed-0 clouds, so its preview stays.
        let previewing = preview && (smart_edit || !draws_new_clouds(&key, || command_params(&key, fields)));
        let mut dialog = ParamDialog::command(key.clone(), title.clone(), params)
            .values(Bind::bound(fields))
            .reset_to(reset)
            .layout(layout_of(&key))
            .previews(previewing)
            // Alt keeps Rotate Canvas's and Auto-Align's Cancel a Cancel, as in the reference application (#14462, #14196).
            .alt_resets(!matches!(key.as_str(), super::rotate_canvas_ui::COMMAND | super::auto_align_ui::COMMAND | "image.trim"))
            // Trace Contour's range alert goes under the filter's name, as in the reference application (#32272).
            .alert_title(if words_range_alerts(&key) {
                title.clone()
            } else if key == "filter.stylize.traceContour" {
                Label::from(tl!("Trace Contour"))
            } else {
                Label::from(tl!("PhotoCraft"))
            });
        if key == "filter.pixelate.mezzotint" {
            // Type is the first control. The default first-field policy skips it for Seed (#30874).
            dialog = dialog.shaped(|dialog| dialog.initial_focus(craft::ui::runtime::focus::Initial::Control));
        }
        if key == "edit.defineCustomShape" {
            dialog = dialog.opens_on_field(true);
        }
        if matches!(key.as_str(), "edit.definePattern" | super::define_brush_dialog::COMMAND | trim_dialog::COMMAND) {
            dialog = dialog.shaped(|dialog| dialog.button_place(craft::ui::dialog::ButtonPlace::Side));
        }
        // Diffuse opens where it was last closed (#29478). Its own key: `memory_scope` holds the values. The open state
        // is given, since an unbound one would be saved under the same key and keep the dialog closed.
        if key == "filter.stylize.diffuse" && !smart_edit {
            dialog = dialog.shaped(|dialog| dialog.opened(Bind::given(true)).remember(SaveKey::new("photocraft.filter.stylize.diffuse.placement")));
        }
        if let Some(canvas) = canvas {
            dialog = dialog.canvas(canvas);
        }
        if let Some(patterns) = &patterns {
            dialog = dialog.patterns(crate::panels::preset_browser::pattern_source(patterns.clone()));
        }
        if key == "image.mode.colorTable" {
            dialog = dialog.extra_buttons(vec![
                ("load".to_owned(), FooterButton::new(tl!("Load…").to_string(), DialogRole::Other).stays_open(true)),
                ("save".to_owned(), FooterButton::new(tl!("Save…").to_string(), DialogRole::Other).stays_open(true)),
            ]);
        }
        // Shadows/Highlights reads and writes its settings as an .SHH file (#26568).
        if key == SHADOWS_HIGHLIGHTS {
            dialog = dialog.extra_buttons(vec![
                ("load".to_owned(), FooterButton::new(tl!("Load…").to_string(), DialogRole::Other).stays_open(true)),
                ("save".to_owned(), FooterButton::new(tl!("Save…").to_string(), DialogRole::Other).stays_open(true)),
            ]);
        }
        if !cfg!(target_arch = "wasm32") && offers_profile_load(&key) {
            dialog = dialog.extra_buttons(vec![("load".to_owned(), FooterButton::new(tl!("Load…").to_string(), DialogRole::Other).stays_open(true))]);
        }
        dialog
    }
}

/// Color Settings and Proof Setup offer Load…, which copies a profile into the app's Profiles folder.
pub(crate) fn offers_profile_load(cmd: &str) -> bool {
    cmd == "edit.colorSettings" || cmd == "view.proofSetup"
}

/// The field Load… selects after importing a profile of `space` and `class`.
///
/// Proof Setup selects any imported destination, including a scanner. Color Settings selects a
/// CMYK or Gray working space, and an RGB working space only for a display or colour-space
/// profile. An RGB scanner or printer profile stays in the folder without changing the working RGB.
pub(crate) fn imported_profile_field(cmd: &str, space: &str, class: &str) -> Option<&'static str> {
    if cmd == "view.proofSetup" {
        return Some("profile");
    }
    if cmd != "edit.colorSettings" {
        return None;
    }
    match space {
        "cmyk" => Some("workingCmyk"),
        "gray" => Some("workingGray"),
        _ if matches!(class, "display" | "colorSpace") => Some("workingRgb"),
        _ => None,
    }
}

/// Load… on Color Settings or Proof Setup: import the picked `.icc` / `.icm` and select it.
pub(crate) fn profile_load(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    if action != "load" {
        return;
    }
    let Some(cmd) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| StackDialog::key(dialog).map(str::to_owned)) else {
        return;
    };
    if !offers_profile_load(&cmd) {
        return;
    }
    let Some(serial) = app.framework.dialogs.open_serial(id) else { return };
    let request = PickRequest::open("file").filter("ICC", &["icc", "icm"]);
    let load = app.ask_file(request, move |app, picked| {
        if app.framework.dialogs.open_serial(id) != Some(serial) {
            return Ok(Value::Null);
        }
        let Picked::Paths(paths) = picked else { return Err(crate::file_dialog::UNEXPECTED.into()) };
        let path = paths.first().and_then(|p| p.to_str()).ok_or(crate::file_dialog::UNEXPECTED)?;
        let name = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let imported = match builtin_copy(&cmd, path) {
            Some(builtin) => builtin,
            // The command reads the selected path with the profile byte limit before allocating.
            None => app.run("edit.importProfile", json!({"path": path, "name": name}))?,
        };
        finish_profile_load(app, id, &cmd, &imported);
        Ok(Value::Null)
    });
    if let Err(e) = load
        && e != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, e);
    }
}

/// The ten Shadows/Highlights settings an .SHH file holds.
const SHADOWS_HIGHLIGHTS_SETTINGS: [&str; 10] =
    ["shadowAmount", "shadowTone", "shadowRadius", "highlightAmount", "highlightTone", "highlightRadius", "blackClip", "whiteClip", "midtone", "color"];

/// Whether `id` is still an open Shadows/Highlights dialog: a picker can answer after it closed.
fn is_shadows_highlights(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(StackDialog::key) == Some(SHADOWS_HIGHLIGHTS)
}

/// Load… and Save… of the Shadows/Highlights dialog `id` (#26568): Load… reads an .SHH file through
/// `shadowsHighlights.presets.load` and sets the ten fields; Save… writes them through
/// `shadowsHighlights.presets.save`. A file that can't be read leaves the fields as they were and says why.
pub(crate) fn shadows_highlights_presets(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    if !is_shadows_highlights(app, id) {
        return;
    }
    let outcome = match action {
        "load" => {
            use photocraft_engine::adjust_cmds::shadows_highlights_shh::{EXT, SIZE};
            let Some(serial) = app.framework.dialogs.open_serial(id) else { return };
            // One byte over the file's size is read at most, so a wrong file is refused without loading it.
            app.pick_file_bytes_limited_titled(&[EXT], SIZE as u64 + 1, tl!("Load"), tl!("Shadow Highlight Settings"), move |app, file| {
                // The answer is for the dialog that asked: one cancelled and opened again keeps its fields.
                if app.framework.dialogs.open_serial(id) != Some(serial) || !is_shadows_highlights(app, id) {
                    return Ok(Value::Null);
                }
                let (name, bytes) = file?;
                // The command's error names its id, not the file: say which file was refused.
                let loaded = app
                    .run("shadowsHighlights.presets.load", json!({"data": photocraft_engine::paint::tile::b64_encode(&bytes)}))
                    .map_err(|e| format!("{}: {e}", crate::file_open::display_name(&name)))?;
                let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return Ok(Value::Null) };
                // The file sets all ten, also to a value a row already shows: no recorded one is held any longer.
                for key in super::shadows_highlights_dialog::recorded_fields() {
                    dialog.clear_field(key);
                }
                for key in SHADOWS_HIGHLIGHTS_SETTINGS {
                    if let Some(v) = loaded.get(key).and_then(Value::as_f64) {
                        dialog.set_field(key, FieldValue::Number(v));
                    }
                }
                Ok(loaded)
            })
        }
        "save" => {
            let Some(mut fields) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()) else { return };
            // The file holds only the rows' ranges: it takes what they show, not a recorded value past them.
            for key in super::shadows_highlights_dialog::recorded_fields() {
                fields.remove(key);
            }
            let params = command_params(SHADOWS_HIGHLIGHTS, &fields);
            let settings: Map<String, Value> =
                SHADOWS_HIGHLIGHTS_SETTINGS.iter().filter_map(|key| params.get(*key).map(|v| ((*key).to_owned(), v.clone()))).collect();
            match app.run("shadowsHighlights.presets.save", Value::Object(settings)) {
                Err(e) => Err(e),
                Ok(made) => match made.get("data").and_then(Value::as_str).and_then(photocraft_engine::paint::tile::b64_decode) {
                    None => Err("the settings command returned no file".to_owned()),
                    Some(bytes) => app.pick_save("Untitled.SHH", move |app, path| {
                        let write = app.services.write.as_mut().ok_or("no writer configured")?;
                        write(&path, &bytes)?;
                        Ok(json!({"path": path}))
                    }),
                },
            }
        }
        _ => return,
    };
    if let Err(e) = outcome
        && e != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, e);
    }
}

/// The built-in working space Color Settings lists with the same bytes as the file at `path`, shaped as an
/// `edit.importProfile` reply, so loading a saved copy selects that entry instead of adding a second one.
fn builtin_copy(cmd: &str, path: &str) -> Option<Value> {
    if cmd != "edit.colorSettings" {
        return None;
    }
    let path = std::path::Path::new(path);
    let len = std::fs::metadata(path).ok()?.len();
    let listed: Vec<String> = Param::parse_list(photocraft_engine::commands::find(cmd)?.params)
        .into_iter()
        .filter(|p| matches!(p.key.as_str(), "workingRgb" | "workingCmyk" | "workingGray"))
        .flat_map(|p| match p.kind {
            ParamKind::Choice { options, .. } => options.into_iter().map(|(id, _)| id).collect(),
            _ => Vec::new(),
        })
        .collect();
    let builtin = craft::cms::Builtin::ALL.iter().filter(|b| listed.iter().any(|id| id == b.id())).find(|b| {
        let bytes = b.profile().to_bytes();
        bytes.len() as u64 == len && photocraft_format::read_file_limited(path, len).is_ok_and(|file| file.as_slice() == bytes.as_slice())
    })?;
    let space = format!("{:?}", builtin.profile().color_space).to_lowercase();
    // Every listed built-in can be a working space, which `display` stands for in `imported_profile_field`.
    Some(json!({"path": builtin.id(), "description": builtin.description(), "class": "display", "colorSpace": space}))
}

/// Apply the dialog selection once the profile is in the Profiles folder, or was found installed or built in.
fn finish_profile_load(app: &mut PhotocraftApp, id: DialogId, cmd: &str, imported: &Value) {
    let path = imported.get("path").and_then(Value::as_str).unwrap_or("");
    let space = imported.get("colorSpace").and_then(Value::as_str).unwrap_or("");
    let class = imported.get("class").and_then(Value::as_str).unwrap_or("");
    let description = imported.get("description").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(path);
    let selected = if let Some(key) = imported_profile_field(cmd, space, class)
        && !path.is_empty()
        && (key != "workingRgb" || usable_working_rgb(app, id, path))
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id)
    {
        dialog.set_field(key, FieldValue::Text(path.to_owned()));
        true
    } else {
        false
    };
    app.ui.status_error = false;
    app.ui.status = if cmd == "edit.colorSettings" && !selected {
        crate::i18n::fmt(tl!("Imported {profile}. It cannot be selected as a working space in Color Settings."), &[("profile", description)])
    } else {
        description.to_owned()
    };
}

/// Whether the imported `path` can be the working RGB space for the rendering intent the Color Settings dialog `id`
/// holds: an RGB space must work as a source and as a destination, which class and colour space alone don't show.
/// Otherwise Load… keeps the previous selection, and OK would not refuse the settings.
fn usable_working_rgb(app: &PhotocraftApp, id: DialogId, path: &str) -> bool {
    let fields = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap_or(Value::Null);
    let mut settings = ColorSettings { working_rgb: path.to_owned(), ..ColorSettings::default() };
    if let Some(intent) = fields.get("intent").and_then(Value::as_str) {
        settings.intent = intent.to_owned();
    }
    photocraft_engine::color_cmds::validate_settings(&settings).is_ok()
}

/// How `command`'s dialog lays out: Edit › Fade has its buttons in a column right of its rows, OK above Cancel and the
/// Preview box under them, as in the reference application (#13815), and so have Replace Color (#26058)
/// and Match Color (#25771); every other dialog stacks its rows over the buttons.
fn layout_of(command: &str) -> ParamLayout {
    if command == super::fade_modes::COMMAND || command == REPLACE_COLOR || command == MATCH_COLOR {
        ParamLayout::Below
    } else if command == color_settings_presets::COMMAND {
        // Color Settings' option groups as groups, captions before their controls (#14227).
        ParamLayout::Document
    } else {
        ParamLayout::Stacked
    }
}

/// Color Settings with the RGB, CMYK and Gray policies all Off: "Ask When Pasting" and "Missing Profiles" are greyed,
/// their values kept; "Ask When Opening" stays (#14245). A row that may hold no value takes no input.
fn color_settings_greying(params: &[Param], fields: &DialogFields) -> Vec<Param> {
    let all_off = ["policyRgb", "policyCmyk", "policyGray"].iter().all(|key| fields.text(key) == Some("off"));
    params.iter().map(|p| if all_off && matches!(p.key.as_str(), "askOnPaste" | "askOnMissing") { p.clone().disabled() } else { p.clone() }).collect()
}

enum ShadowsDefaults {
    Saved,
    Factory,
}

/// Path Blur with an empty `paths` list (`[]`, no path present): Strobe Strength and Strobe Flashes are greyed while
/// keeping their saved values (#31522).
fn path_blur_strobe_greying(params: &[Param], fields: &DialogFields) -> Vec<Param> {
    let no_path = matches!(fields.get("paths"), Some(FieldValue::Json(Value::Array(paths))) if paths.is_empty());
    params.iter().map(|p| if no_path && matches!(p.key.as_str(), "strobeStrength" | "strobeFlashes") { p.clone().disabled() } else { p.clone() }).collect()
}

/// Opens `command`'s schema dialog using the current settings and editing target. The dialog's key
/// is the command; Match Color captures its destination document and layer.
pub fn open(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    open_with_recorded(app, command, None)
}

/// Recorded steps overlay only their explicit values, so omissions must keep the schema defaults.
pub(crate) fn open_recorded_shadows(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    open_checked(app, SHADOWS_HIGHLIGHTS, None, ShadowsDefaults::Factory)
}

/// The ordinary filter dialog, with a recorded step's target settings when supplied.
pub(crate) fn open_with_recorded(app: &mut PhotocraftApp, command: &str, recorded: Option<&Value>) -> Result<DialogId, String> {
    open_checked(app, command, recorded, ShadowsDefaults::Saved)
}

fn open_checked(app: &mut PhotocraftApp, command: &str, recorded: Option<&Value>, defaults: ShadowsDefaults) -> Result<DialogId, String> {
    // Render's drawings on a locked layer: an alert explains the lock instead of opening the dialog. The error
    // stays English for automation; the status bar translates it (`translated_refusal`).
    if let Some(message) = crate::enable_rules::locked_dialog_refusal(app, command) {
        crate::dialogs::alerts::alert(app, message);
        return Err(crate::shortcut_dispatch::LAYER_LOCKED.into());
    }
    small_area_alert(app, command)?;
    flame_path_length_alert(app, command, &Value::Null)?;
    if command == "type.warpText"
        && let Some(targets) = crate::type_tool::formatting_params(app)
    {
        refuse_locked_warp_text(app, &targets)?;
    }
    open_as(app, command, previews(command), None, recorded, &Map::new(), defaults)
}

/// Warp Text's dialog after its question about Faux Bold was answered with OK: its OK removes Faux Bold with the
/// warp, and is refused while another document is active (#32432).
pub(crate) fn open_warp_text_removing_faux_bold(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let fixed = Map::from_iter([(REMOVE_FAUX_BOLD.to_owned(), json!(true))]);
    open_as(app, "type.warpText", previews("type.warpText"), None, None, &fixed, ShadowsDefaults::Saved)
}

/// Warp Text on a type layer with a locked position: the alert says so instead of the dialog (#32434).
/// `params` name the layers as the command reads them.
fn refuse_locked_warp_text(app: &mut PhotocraftApp, params: &Value) -> Result<(), String> {
    crate::type_tool::tell_edited_layer(app);
    let Some(message) = photocraft_engine::type_extra_cmds::warp_text_refusal(&app.session, params) else {
        return Ok(());
    };
    crate::dialogs::alerts::alert(app, tl!(message));
    Err(message.into())
}

/// The settings that name the layers a Warp Text step changes.
const WARP_TARGETS: [&str; 3] = ["layer", "layers", "range"];

/// The [`WARP_TARGETS`] a recorded step's `params` set.
fn own_warp_targets(params: &Value) -> Map<String, Value> {
    WARP_TARGETS.iter().filter_map(|key| params.get(key).filter(|value| !value.is_null()).map(|value| ((*key).to_owned(), value.clone()))).collect()
}

/// The alert of [`refuse_locked_warp_text`] for a recorded step of `command`, played or recorded again. OK runs the
/// step, so the layers its own `params` name decide; a step that names none changes the ones a menu entry would.
/// Asked before the engine's precheck, which refuses without an alert while a selection floats.
pub(crate) fn refuse_recorded_warp_text(app: &mut PhotocraftApp, command: &str, params: &Value) -> Result<(), String> {
    if command != "type.warpText" {
        return Ok(());
    }
    let menu = if own_warp_targets(params).is_empty() { crate::type_tool::formatting_params(app) } else { None };
    refuse_locked_warp_text(app, menu.as_ref().unwrap_or(params))
}

/// Opens Warp Text for a recorded step on the layers its own `params` name. A step that removed Faux Bold opens with
/// that in the dialog's own values, so the preview and OK use it and Style None drops it (#32432).
pub(crate) fn open_recorded_warp_text(app: &mut PhotocraftApp, params: &Value) -> Result<DialogId, String> {
    refuse_recorded_warp_text(app, "type.warpText", params)?;
    let removes = params.get(REMOVE_FAUX_BOLD).and_then(Value::as_bool) == Some(true);
    let fixed = if removes { Map::from_iter([(REMOVE_FAUX_BOLD.to_owned(), json!(true))]) } else { Map::new() };
    open_as(app, "type.warpText", previews("type.warpText"), None, Some(params), &fixed, ShadowsDefaults::Saved)
}

/// The alert of [`flame_path_length_alert`] for a recorded step of `command`, played or recorded
/// again. Asked before the engine's precheck, which refuses without an alert while a selection
/// floats (#30275).
pub(crate) fn refuse_recorded_flame(app: &mut PhotocraftApp, command: &str, params: &Value) -> Result<(), String> {
    if command != photocraft_engine::render_cmds::FLAME {
        return Ok(());
    }
    if crate::enable_rules::locked_dialog_refusal(app, command).is_some() {
        return Ok(());
    }
    flame_path_length_alert(app, command, params)
}

/// Opens Flame for a recorded step, checking the path named by `params` (or the default path when
/// none is recorded) instead of always checking the document's work path (#30275).
pub(crate) fn open_recorded_flame(app: &mut PhotocraftApp, params: &Value) -> Result<DialogId, String> {
    let command = photocraft_engine::render_cmds::FLAME;
    if let Some(message) = crate::enable_rules::locked_dialog_refusal(app, command) {
        crate::dialogs::alerts::alert(app, message);
        return Err(crate::shortcut_dispatch::LAYER_LOCKED.into());
    }
    flame_path_length_alert(app, command, params)?;
    open_as(app, command, previews(command), None, Some(params), &Map::new(), ShadowsDefaults::Saved)
}

/// [`open`] for a recorded step that names its `layer`: Convert to Frame's Width and Height read
/// `%` of that layer, which the step converts, rather than of the active one (#20578).
pub(crate) fn open_for_layer(app: &mut PhotocraftApp, command: &str, layer: Option<photocraft_doc::LayerId>) -> Result<DialogId, String> {
    if layer.is_none() {
        return open(app, command);
    }
    if let Some(message) = crate::enable_rules::locked_dialog_refusal(app, command) {
        crate::dialogs::alerts::alert(app, message);
        return Err(crate::shortcut_dispatch::LAYER_LOCKED.into());
    }
    small_area_alert(app, command)?;
    flame_path_length_alert(app, command, &Value::Null)?;
    open_as(app, command, previews(command), layer, None, &Map::new(), ShadowsDefaults::Saved)
}

/// Picture Frame in an area it is too large for: an alert says so instead of opening the dialog (#31608). The error
/// stays English for automation.
fn small_area_alert(app: &mut PhotocraftApp, command: &str) -> Result<(), String> {
    use photocraft_engine::render_cmds::picture_frame_refusal;
    let Some(why) = (command == PICTURE_FRAME).then(|| picture_frame_refusal(&app.session)).flatten() else { return Ok(()) };
    crate::dialogs::alerts::alert(app, tl!(why));
    Err(why.into())
}

/// Flame on a path outside its length limits: an alert says so instead of opening the dialog (#30275). The error
/// stays English for automation.
fn flame_path_length_alert(app: &mut PhotocraftApp, command: &str, params: &Value) -> Result<(), String> {
    use photocraft_engine::render_cmds::{FLAME, flame_path_length_refusal_for};
    let Some(why) = (command == FLAME).then(|| flame_path_length_refusal_for(&app.session, params)).flatten() else { return Ok(()) };
    crate::dialogs::alerts::alert(app, tl!(why));
    Err(why.into())
}

/// Edit-menu Define Brush Preset reports an empty source before asking for a name.
pub(crate) fn open_define_brush_preset(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    use photocraft_color::{ColorMode, SampleType};

    if app
        .session
        .active()
        .is_some_and(|st| matches!(st.doc.mode, ColorMode::Rgb | ColorMode::Grayscale) && matches!(st.doc.depth, SampleType::U8 | SampleType::U16))
        && photocraft_engine::brush_cmds::brush_source_is_empty(&app.session).is_ok_and(|empty| empty)
    {
        // The same message as the refusal after naming (#14281).
        return Ok(crate::dialogs::alerts::alert(app, tl!(photocraft_engine::brush_cmds::EMPTY_BRUSH_AREA)));
    }
    open(app, "edit.defineBrushPreset")
}

/// [`open`] with the Preview box whether or not `command`'s dialog has one. Rotate Canvas has none (#14462), but the
/// canvas still places a preview that changes the document's size (#1436); its tests reach that path through here.
#[doc(hidden)]
pub fn open_previewing(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    open_as(app, command, true, None, None, &Map::new(), ShadowsDefaults::Saved)
}

/// Fresh Flame dialogs capture the Paths selection (#30270). Recorded steps keep their own choice,
/// including a blank field for the engine fallback. The layer's own path is distinct from a saved `"layer"`.
fn seed_flame_path(app: &PhotocraftApp, command: &str, recorded: Option<&Value>, fields: &mut DialogFields) {
    if command != "filter.render.flame" {
        return;
    }
    let path = match recorded {
        Some(step) => step.get("path").and_then(Value::as_str).map(str::to_owned),
        None => crate::vector_ui::selected_document_path(app).filter(|path| path != "layer" || app.ui.selected_path_saved),
    };
    if let Some(path) = path {
        fields.set("path", path);
    }
}

/// Whether the filter draws a new pattern on every run and its dialog previews it.
fn draws_new_pattern(command: &str) -> bool {
    matches!(command, "filter.pixelate.crystallize" | "filter.pixelate.mezzotint")
}

/// Opens Color Table for a recorded step: its menu lists Web when the step names that table (#14363).
pub(crate) fn open_recorded_color_table(app: &mut PhotocraftApp, params: &Value) -> Result<DialogId, String> {
    open_as(app, rows::COLOR_TABLE, previews(rows::COLOR_TABLE), None, Some(params), &Map::new(), ShadowsDefaults::Saved)
}

/// `recorded` are the params of a recorded step: the targets of a Warp Text step (only that command's) replace the ones
/// a menu entry would change, the `web` table of a Color Table step joins the menu, and Flame's path is its own choice.
/// `fixed` holds values the command needs that no row edits.
fn open_as(
    app: &mut PhotocraftApp,
    command: &str,
    preview: bool,
    layer: Option<photocraft_doc::LayerId>,
    recorded: Option<&Value>,
    fixed: &Map<String, Value>,
    defaults: ShadowsDefaults,
) -> Result<DialogId, String> {
    let spec = photocraft_engine::commands::find(command).ok_or_else(|| format!("{command} has no dialog"))?;
    let mut params = params(app, command, spec.params);
    rows::offer_web_table(command, &mut params, recorded);
    if command == "layer.frame.convert" && layer.is_some() {
        params = params.into_iter().map(|p| crate::menus::frame_convert_row(app, layer, &p.key).unwrap_or(p)).collect();
    }
    let mut fields = fields(app, command, &params);
    // Reduce Noise on a Grayscale document opens with the colour document's last confirmed amount in its blank row; a
    // recorded step's editor puts its own amount over it ([`seed_recorded_color_noise`]), and Reset keeps it ([`builder`]).
    if color_noise_disabled(app, command)
        && let Some(amount) = remembered_color_noise(app)
    {
        fields.set(COLOR_NOISE, amount);
    }
    overlay(&params, fixed, &mut fields);
    // Crystallize and Mezzotint draw a new pattern on every run: the preview and OK share a seed drawn here, and the
    // Seed field keeps its 0 (#27685, #30872).
    if draws_new_pattern(command) {
        fields.set(photocraft_engine::filters_ext::DRAWN_SEED, FieldValue::Json(json!(photocraft_engine::filters_ext::fresh_seed())));
    }
    draw_gallery_seed(command, &mut fields);
    seed_flame_path(app, command, recorded, &mut fields);
    if let Some(recorded) = recorded.filter(|_| command == "type.warpText") {
        // A recorded Warp Text step does not join the history state of an open text edit.
        fields.remove("coalesce");
        // Only Warp Text takes these targets; another command's step keeps what its own rows accept.
        let own = own_warp_targets(recorded);
        if command == "type.warpText" && !own.is_empty() {
            for key in WARP_TARGETS {
                fields.remove(key);
            }
            overlay(&params, &own, &mut fields);
        }
    }
    let params = if command == "edit.definePattern" { super::define_pattern_dialog::rows(app, &fields, params)? } else { params };
    let params = if command == super::define_brush_dialog::COMMAND { brush_name_row(app, &fields, params) } else { params };
    let captured = match (command, layer) {
        (MATCH_COLOR, _) => json!(app.session.active().map(|st| (st.doc.id, st.active_layer))),
        // The Depth Map Source lists this document's alpha channels by index.
        (rows::LENS_BLUR, _) => json!({ LENS_BLUR_DOCUMENT: app.session.active().map(|st| st.doc.id) }),
        ("edit.assignProfile", _) => {
            // The opening choice is this document's own profile: OK on another document would apply it there, and OK
            // after its tag changed would put the opening choice over the newer tag.
            json!({
                ASSIGN_PROFILE_DOCUMENT: app.session.active().map(|st| st.doc.id),
                ASSIGN_PROFILE_TAG: app.session.active().map(|st| assign_profile_tag(&st.doc)),
                ASSIGN_PROFILE_OPENED_ON: assign_profile_open(app).map(|open| open.id),
            })
        }
        (photocraft_engine::presets::levels::AUTO, Some(layer)) => {
            // Auto Options… keeps the Levels layer and document whose menu opened it (#25709).
            fields.set("layer", FieldValue::Json(json!(layer.0)));
            json!({ "frameDocument": app.session.active().map(|st| st.doc.id) })
        }
        _ if fixed.contains_key(REMOVE_FAUX_BOLD) => {
            // The question's OK covers this document only; the host refuses OK on another (#32432).
            json!({ "frameDocument": app.session.active().map(|st| st.doc.id.0) })
        }
        _ => Value::Null,
    };
    round_saved_unsharp_mask(app, command);
    // Replace Color resets Fuzziness to the last confirmed value it opens with.
    // Localized Color Clusters also reopens as saved, but Reset turns it off.
    if command == rows::REPLACE_COLOR
        && let Some(saved) = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(command)))
        && let Some(fuzziness) = ParamDialog::remembered(&params, &saved).get("fuzziness")
    {
        fields.set("fuzziness", fuzziness.clone());
    }
    let mut reset = reset_values(command, &params, &fields);
    if command == MATCH_COLOR {
        for key in MATCH_COLOR_SELECTION_FLAGS {
            set_match_color_selection_checkbox(&mut reset, key, false);
        }
    }
    if command == MATCH_COLOR
        && let Some(saved) = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(command)))
    {
        for key in MATCH_COLOR_SELECTION_FLAGS {
            if let Some(checked) = saved.bool(key) {
                fields.set(key, checked);
            }
        }
    }
    let assign_memory = (command == "edit.assignProfile").then(|| assign_profile_memory_key(app)).flatten();
    // The document's own profile wins where the opening choice is specified (#14233); the per-model pick only opens
    // the documents it leaves open: 32-bit Gray.
    if let Some(key) = &assign_memory
        && !assign_profile_measured(app)
        && let Some(profile) = craft::ui::runtime::memory::saved_value::<Option<String>>(app.ctx(), key)
        && let Some(field) = params.iter().find(|param| param.key == "profile").and_then(|param| field_for(param, &json!(profile)))
    {
        // The current model's list still decides compatibility, including removed installed profiles.
        fields.set("profile", field);
    }
    // Custom's matrix is a grid row, which the framework's memory does not save. Not in `reset`, like any remembered value.
    if command == CUSTOM_FILTER
        && let Some(saved) = craft::ui::runtime::memory::saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(command)))
        && let Some(kernel) = saved.get(CUSTOM_KERNEL)
        && params.iter().any(|param| param.key == CUSTOM_KERNEL && param.accepts(&param.key, kernel))
    {
        fields.set(CUSTOM_KERNEL, kernel.clone());
    }
    // Trim opens on Top left pixel color where Transparent pixels is greyed, also when that was the remembered
    // choice; the four sides keep their stored values (#26687).
    if command == "image.trim" && trim_transparent_refused(app) {
        let saved = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(command)));
        let based = saved.as_ref().and_then(|saved| saved.text("basedOn")).filter(|based| *based != "transparent").unwrap_or("topLeft");
        fields.set("basedOn", based.to_owned());
    }
    // Photoshop titles the Scale Effects… dialog with the longer name (#14996).
    let title = if command == SCALE_EFFECTS {
        Label::from(tl!("Scale Layer Effects"))
    } else if command == "edit.definePattern" {
        Label::from(tl!("Pattern Name"))
    } else if command == super::define_brush_dialog::COMMAND {
        Label::from(tl!("Brush Name"))
    } else {
        dialog_title(command, spec.label)
    };
    // Fade opens with the Opacity of the last confirmed one. Not in `reset`: Reset after a Mode change alone gives 100 %.
    if command == super::fade_modes::COMMAND
        && let Some(opacity) = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &SaveKey::named(super::params::memory_scope(command)))
            .and_then(|saved| saved.number("opacity"))
    {
        fields.set("opacity", opacity);
    }
    // Emboss and Oil Paint open with the last confirmed Angle. Reset restores that opening value.
    if emboss_angle::draws(&filter_of(command))
        && let Some(angle) = emboss_angle::remembered(app.ctx(), command)
    {
        fields.set("angle", angle);
    }
    // Lens Blur opens with the Source of the last confirmed one on this document (#30691). A recorded step that names none
    // runs without one, so its editor shows None.
    if command == rows::LENS_BLUR
        && !crate::bitmap_dialog::is_opening_recorded_step(app.ctx())
        && let Some(source) = rows::remembered_lens_blur_source(app)
    {
        fields.set("depthMap", source);
    }
    // ZigZag opens with the last confirmed or scripted Amount and Ridges; Reset gives the defaults.
    restore_zigzag_numbers(app.ctx(), command, &mut fields);
    // Match Color opens with the amounts of the last confirmed one. Not in `reset`: Alt + Reset gives the defaults.
    if command == MATCH_COLOR {
        super::match_color_amounts::restore(app.ctx(), &mut fields);
    }
    if command == SHADOWS_HIGHLIGHTS {
        let ctx = app.ctx().clone();
        let mut fields = reset.clone();
        let saved_defaults = matches!(defaults, ShadowsDefaults::Saved);
        if saved_defaults {
            apply_shadows_defaults(&ctx, &params, &mut fields);
        }
        // Alt+Reset follows saves and clears made while this very dialog is open. A recorded step keeps the factory
        // baseline, like its opening.
        let reset_target = {
            let (reset, params, opened) = (reset.clone(), params.clone(), fields.clone());
            move |ctx: &egui::Context| {
                let mut target = reset.clone();
                if saved_defaults {
                    apply_shadows_defaults(ctx, &params, &mut target);
                }
                if target != opened {
                    target.set(SHADOWS_RESET_MARK, FieldValue::Bool(true));
                }
                target
            }
        };
        // Show More is a view preference. Save and Shift+Reset touch only the ten adjustment values.
        let mut rows = params.clone();
        let settings = params.into_iter().filter(|p| SHADOWS_HIGHLIGHTS_SETTINGS.contains(&p.key.as_str())).collect();
        rows.push(shadows_defaults_row(settings, reset_target.clone()));
        let build = builder(app, command, title, rows, reset, preview, false);
        return Ok(crate::dialogs::params::open_param_unsaved(app, command, fields, captured, move |fields| build(fields).reset_to(reset_target(&ctx))));
    }
    let build = builder(app, command, title, params, reset, preview, false);
    let own_duotone = command == DUOTONE && document_duotone_type(app).is_some();
    // A document whose row follows its own profile (#14233) opens with the remember key as before, so that the confirmed
    // dialog's remember step sees the saved map it replaces; the per-model pick is read by 32-bit Gray alone.
    let own_profile_row = assign_memory.is_some() && assign_profile_measured(app);
    let id = if own_duotone || (assign_memory.is_some() && !own_profile_row) || matches!(command, HDR_TONING | SCALE_EFFECTS) {
        // Assign Profile owns its per-model pick. HDR Toning (#14737) and Scale Effects (#14994) reopen at their defaults.
        // On a Duotone document the document's own type wins over the last confirmed one (#29005).
        crate::dialogs::params::open_param_unsaved(app, command, fields, captured, build)
    } else if ["layer.matting.defringe", photocraft_engine::lens_cmds::LENS].contains(&command) {
        // Ignore old saved values. Defringe starts at Width 1 (#30573). Lens Correction starts with neutral
        // settings and no profile (#30709).
        crate::dialogs::params::open_param_unsaved(app, command, fields, captured, build)
    } else {
        crate::dialogs::params::open_param(app, command, fields, captured, build)
    };
    if command == MATCH_COLOR {
        reconcile_match_color(app);
    }
    Ok(id)
}

/// Trim greys Transparent pixels while a Background layer is visible, by the engine's own rule (#26687).
fn trim_based_on(app: &PhotocraftApp, command: &str, p: Param) -> Param {
    if command == "image.trim" && p.key == "basedOn" && trim_transparent_refused(app) {
        return p.disabled_options(["transparent".to_owned()]);
    }
    p
}

/// Whether the active document's Trim refuses Transparent pixels: a visible Background ([`photocraft_engine::image_cmds::trim_transparent_refused`]).
fn trim_transparent_refused(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| photocraft_engine::image_cmds::trim_transparent_refused(&st.doc))
}

/// Define Brush Preset's Name row: it opens focused with its whole text selected, so typing replaces the default name
/// at once (#14278), as Define Pattern's does.
fn brush_name_row(app: &PhotocraftApp, fields: &DialogFields, mut params: Vec<Param>) -> Vec<Param> {
    use super::define_name::{BRUSH_NAME_MAX_UTF16_UNITS, BRUSH_NAME_TOO_LONG, brush_name_fits};
    use craft::ui::contract::{Props as _, ShowContainer as _};
    let preview = super::define_brush_dialog::Preview::new(app);
    let initial = fields.text("name").unwrap_or_default().to_owned();
    let name = Param::custom("name", Label::Empty, move |ui, fields, cx| {
        let name = fields.text("name").unwrap_or_default().to_owned();
        craft::ui::layout_components::Row::new()
            .show(ui, |ui, _| {
                preview.show(ui);
                craft::ui::form::Field::new(tl!("Name:")).show(ui, |ui, _| {
                    // The field takes at most 240 UTF-16 units, as the reference application's does; the command
                    // itself stays unlimited for scripts (#18231).
                    let shown = craft::ui::text::TextField::new(tl!("Name:"), Bind::given(name.clone()))
                        .width_chars(24)
                        .max_utf16_units(BRUSH_NAME_MAX_UTF16_UNITS)
                        .default_stop()
                        .select_on_focus()
                        .show(ui);
                    if let Some(value) = shown.value() {
                        fields.set("name", FieldValue::Text(value.clone()));
                    }
                    cx.gesture(&shown.events);
                    cx.unparsed(shown.unparsed);
                });
            })
            .output
    })
    .opens_with(FieldValue::Text(initial))
    .on_set(|fields, key, value| {
        let name = value.as_str().ok_or_else(|| "name must be text".to_owned())?;
        if !brush_name_fits(name) {
            return Err(tl!(BRUSH_NAME_TOO_LONG).to_owned());
        }
        fields.set(key, FieldValue::Text(name.to_owned()));
        Ok(())
    })
    .not_remembered()
    .full_width();
    if let Some(row) = params.iter_mut().find(|p| p.key == "name") {
        *row = name;
    }
    params
}

fn assign_profile_memory_key(app: &PhotocraftApp) -> Option<craft::ui::runtime::memory::SaveKey> {
    use photocraft_doc::ColorMode;
    let name = match app.session.active()?.doc.mode {
        ColorMode::Rgb => "photocraft.assign_profile_rgb",
        ColorMode::Cmyk => "photocraft.assign_profile_cmyk",
        ColorMode::Grayscale => "photocraft.assign_profile_gray",
        _ => return None,
    };
    Some(craft::ui::runtime::memory::SaveKey::new(name))
}

/// Color Settings' Preview box (#14230): on the first time the dialog opens, then as it was when the dialog last
/// closed, by OK or Cancel.
pub(crate) fn color_settings_host(app: &PhotocraftApp, mut dialog: HostedParamDialog) -> HostedParamDialog {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let key = SaveKey::new("photocraft.color_settings_preview");
    if saved_value::<Option<bool>>(app.ctx(), &key) == Some(false) {
        dialog = dialog.preview_off();
    }
    dialog.on_close_values(move |ctx, _, preview| set_saved_value(ctx, &key, Some(preview)))
}

/// Assign Profile keeps its live close values: a pick the user changed is kept per model, and only 32-bit Gray opens
/// on it (the other documents open on their own profile, #14233); Preview is one preference across models. First use retains the hosted dialog's defaults.
pub(crate) fn assign_profile_host(app: &PhotocraftApp, mut dialog: HostedParamDialog) -> HostedParamDialog {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    // Indexed can assign a profile too, even though it has no per-model pick to remember.
    let key = assign_profile_memory_key(app);
    // The entry the dialog opens on for the document's own profile (#14233) is not a pick: leaving it as it is, by OK or
    // Cancel, saves nothing.
    let opened_on = assign_profile_open(app).map(|open| open.id);
    let preview_key = SaveKey::new("photocraft.assign_profile_preview");
    if saved_value::<Option<bool>>(app.ctx(), &preview_key) == Some(false) {
        dialog = dialog.preview_off();
    }
    dialog.on_close_values(move |ctx, fields, preview| {
        if let Some(key) = key
            && let Some(profile) = fields.text("profile")
            && Some(profile) != opened_on.as_deref()
        {
            set_saved_value(ctx, &key, Some(profile.to_owned()));
        }
        set_saved_value(ctx, &preview_key, Some(preview));
    })
}

/// A filter dialog for `command` whose parameters follow `spec` (registry notation) instead of the
/// command's own; `fixed` params (e.g. a plug-in id) are passed through. It remembers nothing.
pub fn open_with_spec(app: &mut PhotocraftApp, command: &str, label: &str, spec: &str, fixed: Map<String, Value>) -> DialogId {
    let params = params(app, command, spec);
    let mut fields = DialogFields::new();
    overlay(&params, &fixed, &mut fields);
    if !fields.contains("target")
        && let Some(target) = captured_target(app, command, true)
    {
        fields.set("target", FieldValue::Json(target));
    }
    let reset = reset_values(command, &params, &fields);
    let build = builder(app, command, title_of(label), params, reset, previews(command), false);
    // PLAN: assumed `open_param_unsaved(app, key, fields, captured, build) -> DialogId` (dialogs-w19): `open_param` without the remember key.
    crate::dialogs::params::open_param_unsaved(app, command, fields, Value::Null, build)
}

/// Convert stored command fractions to the center picker's percentage coordinates.
pub(crate) fn radial_center_percent(recorded: &Map<String, Value>) -> Option<[f64; 2]> {
    let x = recorded.get("centerX").and_then(Value::as_f64);
    let y = recorded.get("centerY").and_then(Value::as_f64);
    (x.is_some() || y.is_some()).then(|| [x.unwrap_or(0.5) * 100.0, y.unwrap_or(0.5) * 100.0])
}

/// The Color Halftone screen angles (`channel1`–`channel4`) among `values` that fit the command's own range
/// (`-10000..=10000`). Callers pass the recorded values the narrower dialog rows refused (#27322).
pub(crate) fn color_halftone_raw_angles<'a>(values: impl IntoIterator<Item = (&'a str, &'a Value)>) -> Vec<(String, FieldValue)> {
    let mut values = values.into_iter().filter(|(key, _)| COLOR_HALFTONE_CHANNELS.contains(key)).peekable();
    if values.peek().is_none() {
        return Vec::new();
    }
    let Some(spec) = photocraft_engine::commands::find(COLOR_HALFTONE) else {
        return Vec::new();
    };
    let raw = Param::parse_list(spec.params);
    values
        .filter_map(|(key, value)| {
            let param = raw.iter().find(|p| p.key == key)?;
            Some((param.key.clone(), field_for(param, value)?))
        })
        .collect()
}

/// Opens `command`'s dialog on the schema defaults overlaid by the `recorded` parameters, for a smart filter, a
/// filter layer, or a recorded Shape Blur step (see `open_step_editor`). The dialog captures `target` and remembers
/// nothing itself; [`finish`] remembers a recorded step's OK.
pub fn open_smart_edit(app: &mut PhotocraftApp, command: &str, recorded: &Map<String, Value>, target: Value) -> Result<DialogId, String> {
    let spec = photocraft_engine::commands::find(command).ok_or_else(|| format!("{command} has no dialog"))?;
    // A filter layer's editor takes the rows of the dialog that made the layer (#11408).
    let layer_rows = command.strip_prefix("filter.").filter(|_| crate::filter_layer_dialog::is_target(&target));
    let layer_rows = layer_rows.map(|filter| format!("{}{filter}", photocraft_engine::filter_layer::NEW_PREFIX));
    let mut params = params(app, layer_rows.as_deref().unwrap_or(command), spec.params);
    let library_shape = command == rows::SHAPE_BLUR && rows::offer_library_shape(&mut params, recorded);
    let base = fields(app, command, &params);
    let reset = reset_values(command, &params, &base);
    let mut opening = base;
    // A Color Lookup filter recorded without interpolation or dither renders with the engine's defaults, not the
    // dialog's (#14419); OK replaces the params, so it opens on what it renders with.
    let as_rendered;
    let recorded = if command == "image.adjustments.colorLookup" {
        as_rendered = photocraft_engine::adjust_cmds::lookup_filter_params(recorded);
        &as_rendered
    } else if command == photocraft_engine::lens_cmds::LENS {
        as_rendered = lens_scale_as_rendered(&mut params, recorded);
        &as_rendered
    } else if is_zigzag(command) {
        as_rendered = zigzag_as_shown(recorded);
        &as_rendered
    } else if command == photocraft_engine::render_cmds::FLAME {
        // A Flame filter recorded before #30294 names its fifth type `multipleFlamesVariousLength`.
        let mut current = recorded.clone();
        photocraft_engine::render_cmds::current_flame_values(command, &mut current);
        as_rendered = current;
        &as_rendered
    } else {
        recorded
    };
    // A Smart Blur filter recorded without a quality renders as High, not the dialog's Low (#31994); `reset` stays Low.
    if command == "filter.blur.smartBlur" && !recorded.contains_key("quality") {
        opening.set("quality", FieldValue::Text("high".into()));
    }
    overlay(&params, recorded, &mut opening);
    emboss_angle::open_whole(command, &mut opening);
    if command == COLOR_HALFTONE {
        // Preserve recorded screen angles that fit the command's wider range when confirming untouched (#27322).
        for (key, field) in color_halftone_raw_angles(recorded.iter().filter(|(k, _)| !opening.contains(k)).map(|(k, v)| (k.as_str(), v))) {
            opening.set(key, field);
        }
    }
    if command == "filter.sharpen.unsharpMask" {
        round_unsharp_mask_fields(&mut opening);
    }
    // A recorded filter bypasses the slider's rounding when its values are overlaid.
    if command == "filter.noise.reduceNoise" {
        for key in REDUCE_NOISE_SLIDERS {
            if let Some(value) = opening.number(key) {
                opening.set(key, value.round());
            }
        }
    }
    if command == super::shadows_highlights_dialog::COMMAND {
        super::shadows_highlights_dialog::whole_signed(&mut opening);
        // Only the public settings in the record can supply held values.
        for key in super::shadows_highlights_dialog::recorded_fields() {
            opening.remove(key);
        }
        for (key, field) in super::shadows_highlights_dialog::hold_recorded(recorded.iter().map(|(k, v)| (k.as_str(), v))) {
            opening.set(key, field);
        }
    }
    if command == rows::RADIAL_BLUR
        && let Some(center) = radial_center_percent(recorded)
    {
        opening.set("center", FieldValue::Point(center));
    }
    if library_shape {
        opening.set("shape", rows::LIBRARY_SHAPE);
    }
    crate::blur_pins::seed_saved_space(&mut opening, command, recorded);
    // A recorded Lens Blur step's editor lists the alpha channels of the document it opened on, as the menu dialog does.
    let target = if command == rows::LENS_BLUR && target.is_null() { json!({ LENS_BLUR_DOCUMENT: app.session.active().map(|st| st.doc.id) }) } else { target };
    let build = builder(app, command, dialog_title(command, spec.label), params, reset, previews(command), true);
    // PLAN: assumed `open_param_unsaved`, as in `open_with_spec`.
    Ok(crate::dialogs::params::open_param_unsaved(app, command, opening, target, build))
}

/// A Lens Correction smart filter renders its Scale within a limit, past the Scale row's track after
/// an Auto Scale that went there. The row's field takes that limit, and the `recorded` Scale comes
/// back within it, so the dialog opens on, and OK sends, what the filter renders.
fn lens_scale_as_rendered(params: &mut [Param], recorded: &Map<String, Value>) -> Map<String, Value> {
    let max = photocraft_engine::lens_cmds::scale_limit(recorded.get(photocraft_engine::lens_cmds::RESOLVED_SCALE));
    if let Some(p) = params.iter_mut().find(|p| p.key == "scale") {
        *p = p.clone().numeric_range(50.0..=max);
    }
    let mut recorded = recorded.clone();
    if let Some(scale) = recorded.get("scale").and_then(Value::as_f64) {
        recorded.insert("scale".into(), json!(scale.clamp(50.0, max)));
    }
    recorded
}

/// [`open_smart_edit`] for a dialog generated from `spec` rather than `command`'s engine spec (a plug-in's own
/// parameters): the `recorded` parameters overlay the spec's defaults. Alt+Cancel restores the defaults and keeps
/// the recorded keys the dialog does not show (a plug-in's `id`).
pub fn open_smart_edit_with_spec(app: &mut PhotocraftApp, command: &str, label: &str, spec: &str, recorded: &Map<String, Value>, target: Value) -> DialogId {
    let params = params(app, command, spec);
    let hidden: Map<String, Value> = recorded.iter().filter(|(k, _)| !params.iter().any(|p| p.key == **k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut fixed = DialogFields::new();
    overlay(&params, &hidden, &mut fixed);
    let reset = reset_values(command, &params, &fixed);
    let mut opening = DialogFields::new();
    overlay(&params, recorded, &mut opening);
    let build = builder(app, command, title_of(label), params, reset, previews(command), true);
    crate::dialogs::params::open_param_unsaved(app, command, opening, target, build)
}

/// Warp Text's rows: the Style menu has an icon beside each style, in the reference's groups (#3656) and None resets
/// the other values (#32426), and OK over an emptied number shows the invalid-entry alert and leaves the dialog open
/// (#32429).
fn warp_text_row(app: &PhotocraftApp, command: &str, p: Param) -> Param {
    if command != warp_text_styles::COMMAND {
        return p;
    }
    match p.key.as_str() {
        warp_text_styles::KEY => warp_text_styles::style_row(app, p),
        "bend" | "horizontalDistortion" | "verticalDistortion" => p.alert_when_empty(),
        _ => p,
    }
}

/// An alert a ZigZag number row raised in this pass, until [`take_zigzag_alert`] opens it (#32479).
#[derive(Clone)]
struct ZigZagAlert {
    alert: craft::ui::text::RangeAlert,
    emptied: bool,
    env: Env,
}

fn zigzag_alert_id() -> egui::Id {
    egui::Id::unique("pc-zigzag-alert")
}

/// Whether `command` is ZigZag (regular filter or Smart Filter edit).
pub(crate) fn is_zigzag(command: &str) -> bool {
    filter_of(command) == "filter.distort.zigZag"
}

/// The alert a ZigZag number row left in this pass, once (#32479).
pub(crate) fn take_zigzag_alert(ctx: &egui::Context) -> Option<Alert<'static>> {
    let ZigZagAlert { mut alert, emptied, env } = ctx.data_mut(|d| d.remove_temp::<Option<ZigZagAlert>>(zigzag_alert_id())).flatten()?;
    Some(if emptied {
        alert.whole = true;
        alert.unit = None;
        alert.unit_kind = None;
        alert.decimals = 0..=0;
        Alert::invalid_entry(tl!("ZigZag"), &alert, &env)
    } else {
        Alert::range(tl!("PhotoCraft"), &alert, &env)
    })
}

/// The alert a ZigZag number row left in this pass, when `key` is the dialog of ZigZag (regular filter or Smart Filter edit).
pub(crate) fn take_zigzag_alert_of(ctx: &egui::Context, key: Option<&str>) -> Option<Alert<'static>> {
    key.filter(|key| is_zigzag(key)).and_then(|_| take_zigzag_alert(ctx))
}

/// The dialog's values as a ZigZag number row last left them, and how often they changed outside it.
#[derive(Clone, Default)]
struct ZigZagTextSession {
    left: Option<DialogFields>,
    outside: u64,
}

fn zigzag_session_id(key: &str) -> egui::Id {
    egui::Id::unique("pc-zigzag-session").with(key)
}

/// The field's edit target: another one once the dialog's values changed outside the row (including dialog Undo/Redo),
/// so the field's own Undo cannot step through text typed before that dialog step.
fn zigzag_text_session(ui: &egui::Ui, key: &str, fields: &DialogFields) -> u64 {
    ui.ctx().data_mut(|d| {
        let session = d.get_temp_mut_or_default::<ZigZagTextSession>(zigzag_session_id(key));
        if session.left.as_ref() != Some(fields) {
            session.left = Some(fields.clone());
            session.outside = session.outside.wrapping_add(1);
        }
        session.outside
    })
}

/// ZigZag's Amount and Ridges rows (#32479): leaving an emptied field (e.g. Tab) raises an alert titled "ZigZag" with
/// plain limits before restoring the previous value, while Enter in an empty field and `"-"` keep today's behaviour,
/// and an out-of-range value still clamps with its own range alert.
fn zigzag_number_row(p: Param, access: Option<char>) -> Param {
    let ParamKind::Range { min, max, default, .. } = p.kind else { return p };
    let key = p.key;
    let label = p.label;
    let unit = p.unit;
    let row_key = key.clone();
    let mut param = Param::custom(key, label.clone(), move |ui, fields, cx| {
        // The row shows whole numbers within its limits, so what it holds is what it shows and what OK sends: a recorded or
        // scripted fraction, out-of-range number or non-number is stored as the value shown.
        let value = fields.number(&row_key).filter(|v| v.is_finite()).map_or(default, |v| zigzag_whole(v, min, max));
        if fields.get(&row_key).is_some_and(|stored| *stored != FieldValue::Number(value)) {
            fields.set(&row_key, value);
        }
        let session = zigzag_text_session(ui, &row_key, fields);
        let mut slider = craft::ui::form::SliderField::new(label.clone(), Bind::given(value).reset(default), min..=max)
            .id_salt(row_key.as_str())
            .edit_target(session)
            .field_decimals(craft::ui::form::FieldDecimals::AtMost(0))
            .after_slider(craft::ui::form::AfterSlider::FocusNumber)
            .step(1.0)
            .typing_decimals(0)
            .commit_typed(true);
        if let Some(kind) = unit {
            slider = slider.unit_kind(kind);
        }
        if let Some(letter) = access {
            slider = slider.caption_access_key(letter, None);
        }
        if let Some(part) = cx.part_key(&row_key) {
            slider = slider.automation_key(part);
        }
        let shown = slider.show(ui);
        cx.gesture(&shown.edit.events);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let emptied_alert = !enter && shown.emptied.is_some();
        if let Some(alert) = shown.out_of_range.clone() {
            ui.ctx().data_mut(|d| d.insert_temp(zigzag_alert_id(), Some(ZigZagAlert { alert, emptied: false, env: Env::of(ui) })));
        } else if let Some(alert) = shown.emptied.clone().filter(|_| emptied_alert) {
            ui.ctx().data_mut(|d| d.insert_temp(zigzag_alert_id(), Some(ZigZagAlert { alert, emptied: true, env: Env::of(ui) })));
        }
        cx.unparsed(shown.edit.unparsed || shown.out_of_range.is_some() || emptied_alert);
        if let Some(v) = shown.edit.events.landed().copied().filter(|v| v.is_finite()) {
            fields.set(&row_key, v);
            ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<ZigZagTextSession>(zigzag_session_id(&row_key)).left = Some(fields.clone()));
        }
        shown.edit.response
    })
    .full_width()
    .opens_with(default)
    .on_set(set_zigzag_number);
    if let Some(letter) = access {
        param = param.access_key(letter);
    }
    param
}

const ZIGZAG_BOUNDS: [(&str, f64, f64); 2] = [("amount", -100.0, 100.0), ("ridges", 0.0, 20.0)];

fn zigzag_bounds(key: &str) -> Option<(f64, f64)> {
    ZIGZAG_BOUNDS.iter().find_map(|&(name, min, max)| (name == key).then_some((min, max)))
}

/// `value` as ZigZag's whole-number rows show it: rounded, then held to `min..=max`. `value` must be finite.
fn zigzag_whole(value: f64, min: f64, max: f64) -> f64 {
    value.round().clamp(min, max)
}

/// The `recorded` parameters of a ZigZag Smart Filter or filter layer with Amount and Ridges as their rows show them, so
/// an OK given before the rows are first drawn sends that too. A value that is not a number is left out: the dialog opens
/// on the default.
fn zigzag_as_shown(recorded: &Map<String, Value>) -> Map<String, Value> {
    let mut recorded = recorded.clone();
    for (name, min, max) in ZIGZAG_BOUNDS {
        if let Some(value) = recorded.remove(name).and_then(|v| v.as_f64()) {
            recorded.insert(name.into(), json!(zigzag_whole(value, min, max)));
        }
    }
    recorded
}

fn set_zigzag_number(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let (min, max) = zigzag_bounds(key).ok_or_else(|| format!("unknown ZigZag field {key}"))?;
    let n = value.as_f64().filter(|v| (min..=max).contains(v)).ok_or_else(|| format!("{key} takes a number from {min} to {max}"))?;
    fields.set(key, FieldValue::Number(zigzag_whole(n, min, max)));
    Ok(())
}

/// Keeps ZigZag's confirmed Amount and Ridges beside the dialog's other saved values: the framework's memory leaves out
/// custom rows (#32479, #32482).
fn remember_zigzag_numbers(ctx: &egui::Context, command: &str, fields: &DialogFields) {
    let key = SaveKey::named(super::params::memory_scope(command));
    let mut saved = craft::ui::runtime::memory::saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    let mut changed = false;
    for (name, min, max) in ZIGZAG_BOUNDS {
        if let Some(value) = fields.number(name).filter(|v| (min..=max).contains(v)).map(|v| zigzag_whole(v, min, max)) {
            saved.set(name, value);
            changed = true;
        }
    }
    if changed {
        craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
    }
}

/// Restores ZigZag's last confirmed or scripted Amount and Ridges when the dialog opens (#32479, #32482).
fn restore_zigzag_numbers(ctx: &egui::Context, command: &str, fields: &mut DialogFields) {
    if !is_zigzag(command) {
        return;
    }
    let key = SaveKey::named(super::params::memory_scope(command));
    let Some(saved) = MemoryStage::peek_saved::<Option<DialogFields>>(ctx, &key) else { return };
    for (name, min, max) in ZIGZAG_BOUNDS {
        if let Some(value) = saved.number(name).filter(|v| (min..=max).contains(v)).map(|v| zigzag_whole(v, min, max)) {
            fields.set(name, value);
        }
    }
}

const WAVE_SLIDERS: [&str; 5] = ["generators", "wavelengthMin", "wavelengthMax", "amplitudeMin", "amplitudeMax"];
const REDUCE_NOISE_SLIDERS: [&str; 4] = ["strength", "preserveDetails", "reduceColorNoise", "sharpenDetails"];
const TILES_SLIDERS: [&str; 2] = ["count", "maxOffset"];

fn wave_slider_row(command: &str, p: Param) -> Param {
    if command == "filter.distort.wave" && WAVE_SLIDERS.contains(&p.key.as_str()) { p.decimals(0) } else { p }
}

/// Crystallize's cell size is a whole number (#27711).
fn crystallize_size_row(command: &str, p: Param) -> Param {
    if command == "filter.pixelate.crystallize" && p.key == "cellSize" { p.decimals(0).access_key('C') } else { p }
}

/// Path Blur's Strobe Strength and Strobe Flashes are whole numbers (#31522).
fn path_blur_strobe_row(command: &str, p: Param) -> Param {
    if command == "filter.blurGallery.pathBlur" && matches!(p.key.as_str(), "strobeStrength" | "strobeFlashes") { p.decimals(0) } else { p }
}

/// Radial Blur's Amount is a whole number from the slider too (#30142).
fn radial_blur_amount_row(command: &str, p: Param) -> Param {
    if command == rows::RADIAL_BLUR && p.key == "amount" { p.decimals(0) } else { p }
}

/// Unsharp Mask's Amount and Threshold are whole numbers, whichever way they are set (#32357).
fn unsharp_mask_whole_row(command: &str, p: Param) -> Param {
    if command == "filter.sharpen.unsharpMask" && matches!(p.key.as_str(), "amount" | "threshold") { p.decimals(0) } else { p }
}

/// Rounds any fractional Amount or Threshold remembered from an older build so the field opens whole (#32357).
fn round_saved_unsharp_mask(app: &PhotocraftApp, command: &str) {
    if filter_of(command) != "filter.sharpen.unsharpMask" {
        return;
    }
    let key = SaveKey::named(super::params::memory_scope(command));
    if let Some(mut saved) = craft::ui::runtime::memory::saved_value::<Option<DialogFields>>(app.ctx(), &key)
        && round_unsharp_mask_fields(&mut saved)
    {
        craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(saved));
    }
}

/// An Amount or Threshold remembered with a fraction runs as the whole number Unsharp Mask's field shows (#32357).
fn round_unsharp_mask_fields(fields: &mut DialogFields) -> bool {
    let mut changed = false;
    for key in ["amount", "threshold"] {
        if let Some(value) = fields.number(key)
            && value.fract() != 0.0
        {
            fields.set(key, FieldValue::Int(value.round_ties_even() as i64));
            changed = true;
        }
    }
    changed
}

/// An Amount or Threshold remembered with a fraction runs as the whole number Unsharp Mask's field shows (#32357).
fn apply_whole_unsharp_mask(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if filter_of(command) == "filter.sharpen.unsharpMask" {
        for key in ["amount", "threshold"] {
            if let Some(value) = fields.number(key) {
                params.insert(key.into(), json!(value.round_ties_even()));
            }
        }
    }
}

/// An Amount remembered or recorded (smart filter, action step) with a fraction, from before the slider moved in whole
/// numbers, runs as Radial Blur's field shows it (#30142). A half remembered or from an action step reaches the field
/// already rounded up; a smart filter's arrives as it is, and the field shows it as the even number.
fn apply_whole_radial_blur_amount(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == rows::RADIAL_BLUR
        && let Some(amount) = fields.number("amount")
    {
        params.insert("amount".into(), json!(amount.round_ties_even()));
    }
}

/// A size remembered with a fraction runs as the whole number Crystallize's field shows (#27711).
fn apply_whole_crystallize_size(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == "filter.pixelate.crystallize"
        && let Some(size) = fields.number("cellSize")
    {
        params.insert("cellSize".into(), json!(size.round_ties_even()));
    }
}

/// A Strobe Strength or Strobe Flashes recorded (smart filter, action step) with a fraction runs as the whole number
/// the field shows (#31522). The engine rounds a half away from zero, the field shows it as the even number.
fn apply_whole_path_blur_strobe(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == "filter.blurGallery.pathBlur" {
        for key in ["strobeStrength", "strobeFlashes"] {
            if let Some(value) = fields.number(key) {
                params.insert(key.into(), json!(value.round_ties_even()));
            }
        }
    }
}

/// Older Reduce Noise dialogs could save fractions. Match the row's precision even before the first edit.
fn apply_whole_reduce_noise_values(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == "filter.noise.reduceNoise" {
        for key in REDUCE_NOISE_SLIDERS {
            if let Some(value) = fields.number(key).filter(|v| v.fract() != 0.0) {
                params.insert(key.into(), json!(value.round()));
            }
        }
    }
}

/// A fraction saved by an older dialog runs as the whole number the field shows (#32174, #32476).
fn apply_whole_slider_values(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    let keys = match command {
        "filter.stylize.tiles" => TILES_SLIDERS,
        "filter.distort.zigZag" => ["amount", "ridges"],
        _ => return,
    };
    for key in keys {
        if let Some(value) = fields.number(key) {
            params.insert(key.into(), json!(value.round_ties_even()));
        }
    }
}

/// The export-to-files options of `command`'s dialog values `map`, as [`command_params`] sends them.
fn export_to_files_params(command: &str, map: &mut Map<String, Value>) {
    // The exports to files take the JPEG quality only for a JPEG (a quality would make a WebP lossy); Layer Comps to
    // Files also for a PDF, whose JPEG encoding takes it (#13949).
    let format = map.get("format").and_then(Value::as_str);
    let takes_quality = if command == "file.export.layerCompsToFiles" {
        // A recorded step may spell the type as the command also takes it (`jpeg`, `.PDF`).
        format.is_some_and(|f| matches!(f.trim_start_matches('.').to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "pdf"))
    } else {
        format == Some("jpg")
    };
    if matches!(command, "file.export.layersToFiles" | "file.export.layerCompsToFiles") && !takes_quality {
        map.remove("quality");
    }
    // Layer Comps to Files sends the chosen file type's options only, its quality among them (#13949).
    if command == "file.export.layerCompsToFiles" {
        crate::menus::view_cmds::nest_layer_comps_export_options(map);
    }
    // Artboards to Files sends its Name Options only while Include Artboard Name is ticked (#13637), and the chosen
    // file type's Export Options only while that box is ticked (#13636).
    if command == "file.export.artboardsToFiles" {
        crate::menus::view_cmds::strip_artboard_name_options(map);
        crate::menus::view_cmds::nest_artboard_export_options(map);
    }
}

/// A blank Flame path uses the same fallback as an omitted path in a recorded step.
fn omit_blank_flame_path(command: &str, map: &mut Map<String, Value>) {
    if command == "filter.render.flame" && map.get("path").and_then(Value::as_str) == Some("") {
        map.remove("path");
    }
}

/// The command parameters of the dialog values `fields`: the plain map, colours as `#rrggbb`,
/// document choices as indices, and Radial Blur's centre as `centerX` / `centerY` and its Amount as
/// the whole number shown. The preview and OK both build their parameters here, so they cannot differ.
pub(crate) fn command_params(command: &str, fields: &DialogFields) -> Value {
    let mut map = match serde_json::to_value(fields) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    for (key, value) in fields.iter() {
        if let FieldValue::Color(rgb) = value {
            map.insert(key.to_owned(), json!(crate::color_picker_ui::hex(*rgb)));
        }
    }
    if command == CONVERT_PROFILE && fields.bool(CONVERT_FLATTEN_ENABLED) == Some(false) {
        // The greyed checkbox is display-only: keep its remembered value but never flatten this document.
        map.insert("flatten".into(), json!(false));
    }
    warp_text_params(command, &mut map);
    rows::library_shape_params(command, &mut map);
    apply_whole_expand_radius(command, fields, &mut map);
    apply_match_color_selection_params(command, fields, &mut map);
    // Replace Color's Selection / Image choice is the thumbnail's view, not a command param (#6281); no other
    // dialog has the key.
    map.remove(crate::dialogs::replace_color_preview::VIEW);
    if let Some(spec) = photocraft_engine::commands::find(command) {
        for key in document_keys(spec.params) {
            if let Some(index) = map.get(&key).and_then(Value::as_str).and_then(|text| text.parse::<i64>().ok()) {
                map.insert(key, json!(index));
            }
        }
    }
    apply_shown_feather_radius(command, fields, &mut map);
    omit_blank_flame_path(command, &mut map);
    // An empty name in these settings editors keeps the command's generated name.
    if matches!(command, "layer.frame.convert" | "image.duplicate") && map.get("name").and_then(Value::as_str) == Some("") {
        map.remove("name");
    }
    // The Batch and Create Droplet forms' "Ungrouped Actions" entry (#13672) is no set: its actions run by their
    // name alone.
    if matches!(command, "file.automate.batch" | "file.automate.createDroplet") && map.get("set").and_then(Value::as_str) == Some("") {
        map.remove("set");
    }
    export_to_files_params(command, &mut map);
    crate::dialogs::file_forms::nest_script_event(command, &mut map);
    if command == crate::menus::view_cmds::DATA_SETS {
        crate::menus::view_cmds::nest_data_sets_compatibility(&mut map);
    }
    // An emptied embedded LUT is no data: a stored empty `data` would be read over the chosen `lut`.
    if command == "image.adjustments.colorLookup" && map.get("data").and_then(Value::as_str).is_some_and(str::is_empty) {
        map.remove("data");
    }
    // Data Order and Table Order belong to a `.cube` (#14423): values kept from one are not sent for another LUT.
    if command == "image.adjustments.colorLookup" && !rows::lut_is_cube(fields) {
        map.remove("dataOrder");
        map.remove("tableOrder");
    }
    if command == "image.mode.indexedColor" {
        // The matte colour row belongs to the "custom" choice, which the command takes as the colour itself.
        let color = map.remove(rows::MATTE_COLOR);
        if map.get("matte").and_then(Value::as_str) == Some("custom")
            && let Some(color) = color
        {
            map.insert("matte".into(), color);
        }
    }
    // Lens Blur's Source menu names an alpha channel `channel:N` (by index: two channels may share a name); the command
    // takes the `channel` source and the channel's index.
    if command == rows::LENS_BLUR
        && let Some(index) = map.get("depthMap").and_then(Value::as_str).and_then(rows::channel_of_choice)
    {
        map.insert("depthMap".into(), json!("channel"));
        map.insert("depthChannel".into(), json!(index));
    }
    apply_whole_radial_blur_amount(command, fields, &mut map);
    // Older Wave dialogs could remember fractions that the field now shows as a whole number.
    if command == "filter.distort.wave" {
        for key in WAVE_SLIDERS {
            if let Some(value) = fields.number(key) {
                map.insert(key.into(), json!(value.round_ties_even()));
            }
        }
    }
    apply_whole_crystallize_size(command, fields, &mut map);
    apply_whole_path_blur_strobe(command, fields, &mut map);
    apply_whole_slider_values(command, fields, &mut map);
    apply_whole_reduce_noise_values(command, fields, &mut map);
    apply_whole_unsharp_mask(command, fields, &mut map);
    super::shadows_highlights_dialog::send_recorded(command, &mut map);
    if command == rows::RADIAL_BLUR
        && let Some([x, y]) = fields.point("center")
    {
        map.remove("center");
        map.insert("centerX".into(), json!(x / 100.0));
        map.insert("centerY".into(), json!(y / 100.0));
    }
    fold_line_angle(command, fields, &mut map);
    // A preset picked after Load… replaces the loaded table: its colours and transparent entry are not sent with
    // the preset, in the preview or at OK (#24019).
    if command == "image.mode.colorTable"
        && let Value::Object(params) = crate::color_table_ui::command_params(fields, Value::Object(std::mem::take(&mut map)))
    {
        map = params;
    }
    crate::blur_pins::sync_selected_pin_payload(command, fields, &mut map);
    if command == crate::dialogs::contact_sheet_ui::COMMAND {
        crate::dialogs::contact_sheet_ui::command_params(&mut map);
    }
    if command == crate::dialogs::lens_batch_ui::COMMAND {
        crate::dialogs::lens_batch_ui::command_params(&mut map);
    }
    if command == crate::dialogs::image_processor_ui::COMMAND {
        crate::dialogs::image_processor_ui::nest(&mut map);
    }
    adapt_save_selection(command, &mut map);
    if command == "file.automate.batch" {
        crate::menus::view_cmds::dialogs::batch_error_params(&mut map);
        crate::menus::view_cmds::dialogs::batch_set_params(&mut map);
    }
    if command == super::rotate_canvas_ui::COMMAND {
        super::rotate_canvas_ui::command_params(&mut map);
    }
    if command == super::auto_align_ui::COMMAND {
        super::auto_align_ui::command_params(&mut map, fields);
    }
    adapt_calculations_sources(command, &mut map);
    // After dialog keys have been reshaped into command keys (Image Processor's jpeg/width
    // becomes jpeg.width, and so on). Doing this earlier dropped those rows.
    // Drop display-only and other keys a closed schema does not take (Bitmap's Input row is
    // `inputResolution`; dispatch would reject it and OK would leave the document unchanged).
    if let Some(spec) = photocraft_engine::commands::find(command)
        && let Some(schema) = photocraft_engine::param_schema::of(spec)
        && !schema.open()
        && !photocraft_engine::is_incomplete(command)
    {
        const KEEP: &[&str] = &["coalesce", "target", "layer", "channel", "targetChannel", "document"];
        map.retain(|key, _| key.starts_with('_') || KEEP.contains(&key.as_str()) || schema.has_key(key));
    }
    params_of(&map)
}

/// Send Save Selection's destination as the channel selector its choice id stands for.
fn adapt_save_selection(command: &str, map: &mut Map<String, Value>) {
    if command == "select.saveSelection" {
        crate::menus::view_cmds::dialogs::save_selection_params(map);
    }
}

/// Nest the Calculations picker fields before command-schema filtering.
fn adapt_calculations_sources(command: &str, map: &mut Map<String, Value>) {
    if command == super::calculations_ui::COMMAND {
        crate::menus::view_cmds::dialogs::nest_calculations_sources(map);
    }
}

/// The dialog values as the plain JSON map.
fn fields_map(fields: &DialogFields) -> Map<String, Value> {
    match serde_json::to_value(fields) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Match Color preview and OK may only edit the document and layer that opened the dialog:
/// `destination` is what the dialog captured, `fields` the plain map of its values.
pub(crate) fn validate_match_color_destination(app: &PhotocraftApp, command: &str, destination: &Value, fields: &Map<String, Value>) -> Result<(), String> {
    if command != MATCH_COLOR {
        return Ok(());
    }
    let st = app.session.active().ok_or("the Match Color destination is no longer open")?;
    if *destination != json!((st.doc.id, st.active_layer))
        || st.active_layer.is_some_and(|id| st.doc.layer(id).is_none())
        || fields.get("layer").is_some_and(|layer| st.active_layer.is_none_or(|id| layer.as_u64() != Some(id.0)))
    {
        return Err("the Match Color destination changed while its dialog was open".into());
    }
    let params = app.with_mask_target(MATCH_COLOR, params_of(fields));
    if let Some(reason) = app.session.disabled_reason_with(MATCH_COLOR, &params) {
        return Err(reason);
    }
    Ok(())
}

/// Lens Blur's Depth Map Source names an alpha channel by its index in the document the dialog opened on (`captured`):
/// if another document became active since (the control channel can switch it under the dialog), that index would pick
/// a channel of the other document, so preview and OK refuse it. The other sources do not name a channel.
/// `depth_map` is the `depthMap` param as [`command_params`] makes it.
pub(crate) fn validate_lens_blur_document(app: &PhotocraftApp, command: &str, captured: &Value, depth_map: Option<&str>) -> Result<(), String> {
    if command != rows::LENS_BLUR || depth_map != Some("channel") {
        return Ok(());
    }
    // Only the dialog `open` made captures its document; a Smart Filter edit captures its own target and is checked there.
    let Some(opened) = captured.get(LENS_BLUR_DOCUMENT) else { return Ok(()) };
    let opened = opened.as_u64();
    let active = app.session.active().map(|st| st.doc.id.0);
    if opened.is_some() && opened == active { Ok(()) } else { Err("the Lens Blur depth map channel belongs to another document".into()) }
}

/// The held-OK check: Match Color's destination and Lens Blur's depth channel document captured at open still hold.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let destination = crate::dialogs::params::captured(app, &result.key);
    let fields = fields_map(&result.fields);
    crate::dialogs::define_name::check(app, &result.key, &fields)?;
    validate_match_color_destination(app, &result.key, &destination, &fields).map_err(Label::from)?;
    let mut params = command_params(&result.key, &result.fields);
    if result.key == super::calculations_ui::COMMAND {
        crate::view_cmds::dialogs::resolve_calculations_sources(app, &destination, &mut params).map_err(Label::from)?;
    }
    validate_lens_blur_document(app, &result.key, &destination, params.get("depthMap").and_then(Value::as_str)).map_err(Label::from)?;
    validate_assign_profile_document(app, &result.key, &destination, &fields).map_err(Label::from)?;
    validate_match_color_source_layer(app, &result.key, &fields).map_err(Label::from)
}

/// A fingerprint of the document's ICC tag: equal while the tag is, and different for an added, removed or replaced one.
fn assign_profile_tag(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    doc.icc_profile.as_ref().map(|bytes| bytes.as_slice()).hash(&mut hasher);
    hasher.finish()
}

/// Assign Profile opens on the profile of the document it opened on (#14233), so OK refuses when that choice no longer
/// stands for the document: another document became active since (the control channel can switch it under the dialog),
/// or the document's tag changed since and the form still holds the entry it opened on, `none` for a document that was
/// untagged say, which would remove a profile nobody chose to remove. A choice the user changed is theirs and is kept.
/// A dialog not made by `open` captured no document.
fn validate_assign_profile_document(app: &PhotocraftApp, command: &str, captured: &Value, fields: &Map<String, Value>) -> Result<(), String> {
    if command != "edit.assignProfile" {
        return Ok(());
    }
    let Some(opened) = captured.get(ASSIGN_PROFILE_DOCUMENT) else { return Ok(()) };
    let opened = opened.as_u64();
    let active = app.session.active();
    if opened.is_none() || opened != active.map(|st| st.doc.id.0) {
        return Err("the document Assign Profile opened on is no longer the active document".into());
    }
    let changed = active.is_some_and(|st| captured.get(ASSIGN_PROFILE_TAG).and_then(Value::as_u64) != Some(assign_profile_tag(&st.doc)));
    let untouched = captured.get(ASSIGN_PROFILE_OPENED_ON).and_then(Value::as_str).is_some_and(|id| fields.get("profile").and_then(Value::as_str) == Some(id));
    if changed && untouched {
        return Err("the profile of the document changed while Assign Profile was open".into());
    }
    // An entry chosen because it is the document's tag stands for that tag only while it still resolves to it: `working`
    // after Color Settings changed the working space, or an installed profile whose file changed or went away, would
    // assign something else than the tag the document has. A choice the user changed is theirs and is not checked.
    if untouched
        && let Some(st) = active
        && let Some(id) = captured.get(ASSIGN_PROFILE_OPENED_ON).and_then(Value::as_str)
        && !matches!(id, "none" | "document" | "embedded")
        && let Some(tagged) = st.doc.icc_profile.as_ref().and_then(|bytes| photocraft_engine::color_cmds::profile_from_bytes(bytes).ok())
        && !assign_profile_entry_is(app, &st.doc, id, &tagged)
    {
        return Err("the profile Assign Profile opened on is no longer the document's profile".into());
    }
    Ok(())
}

/// Whether the menu entry `id` resolves, for this document, to the profile `tagged` (same colour space, description
/// and colours).
fn assign_profile_entry_is(app: &PhotocraftApp, doc: &Document, id: &str, tagged: &craft::cms::Profile) -> bool {
    app.session
        .color()
        .resolve(id, Some(doc), None)
        .is_ok_and(|p| p.color_space == photocraft_engine::color_cmds::mode_space(doc.mode) && p.description == tagged.description && p.same_colors(tagged))
}

/// The chosen source must be an open document, and an explicit source layer must be in it: a closed or invalid source
/// or a missing layer refuses OK instead of falling back to another document or to Merged.
fn validate_match_color_source_layer(app: &PhotocraftApp, command: &str, fields: &Map<String, Value>) -> Result<(), String> {
    if command != MATCH_COLOR {
        return Ok(());
    }
    let source = fields.get("source").and_then(|source| source.as_u64().or_else(|| source.as_str()?.parse().ok())).and_then(|i| usize::try_from(i).ok());
    let source = match source {
        Some(index) => Some(app.session.documents().get(index).ok_or("the Match Color source document is not open")?),
        None => None,
    };
    let Some(layer) = fields.get("sourceLayer").filter(|layer| !layer.is_null()) else { return Ok(()) };
    let Some(source) = source else { return Ok(()) };
    let listed =
        source.doc.walk().into_iter().any(|(_, _, l)| layer.as_u64() == Some(l.id.0) || layer.as_i64().is_some_and(|v| i64::try_from(l.id.0) == Ok(v)));
    if listed { Ok(()) } else { Err("the Match Color source layer is not in the source document".into()) }
}

/// A filter dialog was cancelled: its preview goes, and the playing action it paused ends.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, dialog: DialogId) {
    app.filter_preview = None;
    if let Some(token) = crate::actions::token_of(app, dialog) {
        crate::actions::stopped(app, token);
    }
}

/// The document index Match Color's `source` row holds (a choice id, so text; a number from a caller).
fn source_index(fields: &Map<String, Value>) -> Option<usize> {
    let source = fields.get("source")?;
    source.as_u64().or_else(|| source.as_str()?.parse().ok()).and_then(|i| usize::try_from(i).ok())
}

pub(super) fn set_match_color_selection_checkbox(fields: &mut DialogFields, key: &str, checked: bool) {
    fields.set(key, checked);
    fields.set(format!("__{key}Edited"), true);
}

/// A radius remembered from before Expand's slider moved in whole pixels goes out as the field shows it (#26983).
fn apply_whole_expand_radius(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == "select.modify.expand"
        && let Some(radius) = fields.number("radius")
    {
        params.insert("radius".into(), json!(radius.round_ties_even()));
    }
}

fn apply_match_color_selection_params(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == MATCH_COLOR && fields.contains(MATCH_COLOR_SELECTIONS) {
        for key in MATCH_COLOR_SELECTION_FLAGS {
            let (enabled, checked) = match_color_selection_checkbox(fields, key);
            params.insert(key.into(), json!(enabled && checked));
        }
        // Ignore Selection is greyed and unchecked without a target selection; the value behind the display is not sent.
        if fields.bool(MATCH_COLOR_TARGET_SELECTED) != Some(true) && params.contains_key("ignoreSelection") {
            params.insert("ignoreSelection".into(), json!(false));
        }
    }
}

/// Feather keeps typed tenths of a pixel; its arrow keys still move whole pixels (#27210).
fn feather_radius_row(command: &str, p: Param) -> Param {
    if command == "select.modify.feather" && p.key == "radius" { p.typed_decimals(FEATHER_RADIUS_DECIMALS) } else { p }
}

/// The slider and remembered values hold more digits than Feather's field shows: OK sends the shown ones (#27210).
fn apply_shown_feather_radius(command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == "select.modify.feather"
        && let Some(radius) = fields.number("radius")
        && let Ok(shown) = format!("{radius:.FEATHER_RADIUS_DECIMALS$}").parse::<f64>()
    {
        params.insert("radius".into(), json!(shown));
    }
}

/// The custom rows are excluded from generic form memory. Store their confirmed choices alongside
/// the other dialog values. Disabled rows keep the raw choice behind their display-only state.
fn remember_match_color_selections(ctx: &egui::Context, fields: &DialogFields) {
    use craft::ui::runtime::memory::{saved_value, set_saved_value};
    let key = SaveKey::named(super::params::memory_scope(MATCH_COLOR));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    for flag in MATCH_COLOR_SELECTION_FLAGS {
        let (enabled, checked) = match_color_selection_checkbox(fields, flag);
        if let Some(value) = if enabled { Some(checked) } else { fields.bool(flag) } {
            saved.set(flag, value);
        }
    }
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

/// Whether the checkbox can be edited and what it shows. A disabled box can display a checkmark
/// without sending a selection flag to the command.
pub(super) fn match_color_selection_checkbox(fields: &DialogFields, key: &str) -> (bool, bool) {
    let Some(FieldValue::Json(Value::Array(selections))) = fields.get(MATCH_COLOR_SELECTIONS) else {
        return (true, fields.bool(key).unwrap_or(false));
    };
    let target_selected = fields.bool(MATCH_COLOR_TARGET_SELECTED).unwrap_or(false);
    let source = fields.text("source").and_then(|v| v.parse::<usize>().ok()).or_else(|| fields.int("source").and_then(|v| usize::try_from(v).ok()));
    let Some(source_selected) = source.and_then(|index| selections.get(index)).and_then(Value::as_bool) else {
        return (false, target_selected);
    };
    if !selections.iter().any(|selected| selected.as_bool() == Some(true)) {
        return (false, false);
    }
    // In the measured two-selection case both start checked, unless edited in this dialog.
    // Mixed-selection cases keep the existing field value.
    let default_checked = target_selected && source_selected && fields.bool(&format!("__{key}Edited")) != Some(true);
    let checked = default_checked || fields.bool(key).unwrap_or(false);
    (true, checked)
}

/// Runs [`refresh_match_color_sources`] on the open Match Color dialog and writes back what it changed: the source
/// index after a document closed, a source layer that was deleted, and the identities it compares the next frame with.
pub(crate) fn reconcile_match_color(app: &mut PhotocraftApp) {
    let id = dialog_id(MATCH_COLOR);
    if app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none() {
        return;
    }
    match_color_dialog::preview_shortcut(app);
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return };
    let mut fields = fields_map(dialog.fields());
    fields.insert("__command".into(), json!(MATCH_COLOR));
    let before = fields.clone();
    refresh_match_color_sources(&app.session, &mut fields);
    match_color_dialog::refresh_thumbnail(app, &fields);
    if fields == before {
        return;
    }
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    for (key, value) in &fields {
        if before.get(key) != Some(value) {
            match value.as_str().filter(|_| key == "source") {
                Some(text) => dialog.set_field(key.clone(), FieldValue::Text(text.to_owned())),
                None => dialog.set_field(key.clone(), FieldValue::Json(value.clone())),
            }
        }
    }
    for key in before.keys().filter(|key| !fields.contains_key(*key)) {
        dialog.clear_field(key);
    }
}

/// Selection facts for the shown controls and the command sent by OK.
fn match_color_selection_state(session: &photocraft_engine::Session) -> (Value, bool) {
    let sources = json!(session.documents().iter().map(|st| st.doc.selection.is_some()).collect::<Vec<_>>());
    let target = session.active().is_some_and(|st| st.doc.selection.is_some());
    (sources, target)
}

/// Keep Match Color's source choices live without reinterpreting a shifted document index.
/// Rebuild layer lists only when a document changes; a closed source remains visibly unavailable.
pub(crate) fn refresh_match_color_sources(session: &photocraft_engine::Session, fields: &mut Map<String, Value>) {
    if fields.get("__command").and_then(Value::as_str) != Some(MATCH_COLOR) {
        return;
    }
    let documents = session.documents();
    let (selections, target_selected) = match_color_selection_state(session);
    fields.insert(MATCH_COLOR_SELECTIONS.into(), selections);
    fields.insert(MATCH_COLOR_TARGET_SELECTED.into(), json!(target_selected));
    let state = json!(documents.iter().map(|st| (st.doc.id.0, st.revision, &st.doc.name)).collect::<Vec<_>>());
    if fields.get("__sourceState") == Some(&state) {
        return;
    }
    let old_index = source_index(fields);
    let selected = old_index.and_then(|i| fields.get("__sourceDocuments")?.as_array()?.get(i)?.as_u64());
    let mut ids: Vec<_> = documents.iter().map(|st| st.doc.id.0).collect();
    let mut names: Vec<_> = documents.iter().map(|st| st.doc.name.clone()).collect();
    let mut layers: Vec<Value> = documents
        .iter()
        .map(|st| json!(st.doc.walk().into_iter().rev().map(|(_, _, layer)| json!({"id": layer.id, "name": layer.name})).collect::<Vec<_>>()))
        .collect();
    if let Some(id) = selected {
        let index = ids.iter().position(|current| *current == id).unwrap_or_else(|| {
            let index = ids.len();
            // Keep the missing identity at an invalid engine index, rather than sampling its successor.
            ids.push(id);
            names.push(tl!("Closed document").into());
            layers.push(Value::Null);
            index
        });
        fields.insert("source".into(), json!(index.to_string()));
    }
    let source = source_index(fields);
    if let Some(layer) = fields.get("sourceLayer").and_then(Value::as_u64) {
        let contains_layer = |choices: Option<&Value>| {
            choices.and_then(Value::as_array).is_some_and(|choices| choices.iter().any(|choice| choice.get("id").and_then(Value::as_u64) == Some(layer)))
        };
        // A deleted choice can reset to Merged. An explicitly unavailable reference must
        // survive refresh and reach the engine, which rejects it.
        let previous = old_index.and_then(|i| fields.get("__sourceLayers")?.as_array()?.get(i));
        if contains_layer(previous) && !contains_layer(source.and_then(|i| layers.get(i))) {
            fields.remove("sourceLayer");
        }
    }
    fields.insert("__docs".into(), json!(names));
    fields.insert("__sourceDocuments".into(), json!(ids));
    fields.insert("__sourceLayers".into(), json!(layers));
    fields.insert("__sourceState".into(), state);
}

/// Assign Profile offers only the profiles the document's colour mode can take (#4951): the
/// command refuses one of another colour space. `__profiles` lists them for the `profile` menu,
/// and a remembered choice that doesn't fit this document falls back to the working space.
fn assign_profile_defaults(app: &PhotocraftApp, fields: &mut Map<String, Value>) {
    let Some(st) = app.session.active() else { return };
    let Some(spec) = photocraft_engine::commands::find("edit.assignProfile") else { return };
    let space = photocraft_engine::color_cmds::mode_space(st.doc.mode);
    let fits = |name: &str| name == "none" || app.session.color().resolve(name, Some(&st.doc), None).is_ok_and(|p| p.color_space == space);
    let builtin: Vec<String> = Param::parse_list(spec.params)
        .into_iter()
        .filter(|p| p.key == "profile")
        .flat_map(|p| match p.kind {
            ParamKind::Choice { options, .. } => options.into_iter().map(|(id, _)| id).collect(),
            _ => Vec::new(),
        })
        .collect();
    let installed: Vec<_> = photocraft_engine::installed_profiles::installed().into_iter().filter(|i| i.is_destination()).collect();
    let allowed: Vec<String> =
        builtin.iter().filter(|name| fits(name)).cloned().chain(installed.iter().filter(|i| i.color_space == space).map(|i| i.path.clone())).collect();
    // A path nobody lists (typed by an agent) is left alone: the command decides about it.
    let listed = |cur: &str| builtin.iter().any(|name| name == cur) || installed.iter().any(|i| i.path == cur);
    if fields.get("profile").and_then(Value::as_str).is_some_and(|cur| listed(cur) && !allowed.iter().any(|name| name == cur)) {
        fields.insert("profile".into(), json!("working"));
    }
    fields.insert("__profiles".into(), json!(allowed));
}

/// What the Assign Profile menu opens on: the choice that is the document's current tag.
struct AssignOpen {
    /// The menu entry to select.
    id: String,
    /// The entry's label when the menu does not list it yet (a profile only the document carries).
    description: Option<String>,
}

/// Keeps the Assign Profile entries the document's colour mode can take, plus the document's own
/// profile when the menu does not list it (#14233).
fn assign_profile_restrict(options: &mut Vec<(String, Label)>, allowed: &[String], own_profile: Option<&AssignOpen>) {
    options.retain(|(id, _)| allowed.contains(id));
    if let Some(AssignOpen { id, description: Some(description) }) = own_profile {
        options.push((id.clone(), Label::from(description.clone())));
    }
}

/// Remembers the choices of the confirmed Assign Profile dialog. On a document whose `profile` row follows the
/// document the row is not remembered, so the framework would replace the saved values with a map without it and
/// wipe the choice a Duotone or 32-bit Gray document opens on (#14233). The choice saved before is put back then: a
/// pick on such a document lives in the per-model memory of the dialog, and is not a choice for the documents this
/// memory serves. Only a dialog that did not open on its document's own profile (a Duotone or 32-bit Gray document)
/// remembers its pick here, as it did before the opening followed the document. The document's own entry (a profile
/// the menu does not list) is not a choice to carry to other documents.
fn remember_assign_profile(ctx: &egui::Context, result: &ParamResult, captured: &Value) {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let key = SaveKey::named(super::params::memory_scope(&result.key));
    let before = saved_value::<Option<DialogFields>>(ctx, &key).and_then(|saved| saved.get("profile").cloned());
    result.remember(ctx);
    let opened_on = captured.get(ASSIGN_PROFILE_OPENED_ON).and_then(Value::as_str);
    let chosen = result.fields.text("profile").filter(|id| opened_on.is_none() && !id.is_empty() && !matches!(*id, "document" | "embedded"));
    let keep = match chosen {
        Some(id) => Some(FieldValue::Text(id.to_owned())),
        None => before,
    };
    if let Some(keep) = keep {
        let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
        if !saved.contains("profile") {
            saved.set("profile", keep);
            set_saved_value(ctx, &key, Some(saved));
        }
    }
}

/// Whether this row is Assign Profile's profile menu, opening on the document's own profile (#14233).
fn assign_profile_row_follows_document(app: &PhotocraftApp, command: &str, key: &str) -> bool {
    command == "edit.assignProfile" && key == "profile" && assign_profile_measured(app)
}

/// Whether the active document is one whose opening choice is specified (#14233). Duotone and
/// 32-bit Gray documents are not: they keep the remembered choice they always opened on.
fn assign_profile_measured(app: &PhotocraftApp) -> bool {
    use photocraft_engine::color_cmds::mode_space;
    app.session.active().is_some_and(|st| {
        let doc = &st.doc;
        let gray_32 = mode_space(doc.mode) == craft::cms::ColorSpace::Gray && doc.depth == photocraft_doc::SampleType::F32;
        doc.mode != photocraft_doc::ColorMode::Duotone && !gray_32
    })
}

/// The entry Assign Profile opens on, so OK at once keeps the document's profile (#14233): `none`
/// for an untagged document, `working` for one tagged with its colour model's working space, else
/// the listed profile with the same description and colours, else a `document` entry for the
/// embedded one. A tag that cannot be read (corrupt, or for another colour space) opens on an
/// `embedded` entry, which the command keeps as it is. `None` for a document whose opening is not
/// specified (see [`assign_profile_measured`]).
fn assign_profile_open(app: &PhotocraftApp) -> Option<AssignOpen> {
    use photocraft_engine::color_cmds::{mode_space, profile_from_bytes};
    if !assign_profile_measured(app) {
        return None;
    }
    let doc = &app.session.active()?.doc;
    let space = mode_space(doc.mode);
    let tagged = doc.icc_profile.as_ref().and_then(|bytes| profile_from_bytes(bytes).ok()).filter(|p| p.color_space == space);
    let Some(tagged) = tagged else {
        // A tag that cannot be read is still the document's profile: it gets its own `embedded` entry, which the command
        // keeps byte for byte (`document` would replace it with the working profile), so OK at once does not remove it. Only an absent tag is `none`.
        return Some(match doc.icc_profile {
            Some(_) => AssignOpen { id: "embedded".into(), description: Some(tl!("Embedded profile (not readable)").to_string()) },
            None => AssignOpen { id: "none".into(), description: None },
        });
    };
    // The same description is not enough: two profiles can share one and differ in colours.
    let working = app.session.color().working(doc.mode);
    if working.description == tagged.description && working.same_colors(&tagged) {
        return Some(AssignOpen { id: "working".into(), description: None });
    }
    let spec = photocraft_engine::commands::find("edit.assignProfile")?;
    let builtin = Param::parse_list(spec.params).into_iter().filter(|p| p.key == "profile").flat_map(|p| match p.kind {
        ParamKind::Choice { options, .. } => options.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        _ => Vec::new(),
    });
    // The catalogue holds each file's trimmed description (the file name when it has none), so a file with another one
    // is rejected here without reading it; only candidates that can match are resolved below.
    let described = tagged.description.trim();
    let installed = photocraft_engine::installed_profiles::installed()
        .into_iter()
        .filter(|i| i.is_destination() && i.color_space == space && (described.is_empty() || i.description == described))
        .map(|i| i.path);
    let same = |id: &String| !matches!(id.as_str(), "none" | "working") && assign_profile_entry_is(app, doc, id, &tagged);
    let listed = builtin.chain(installed).find(same);
    Some(match listed {
        Some(id) => AssignOpen { id, description: None },
        None => AssignOpen { id: "document".into(), description: Some(tagged.description.clone()) },
    })
}

/// Arbitrary rotation starts at the angle that straightens the ruler line, when there is one.
fn straighten_defaults(app: &PhotocraftApp, fields: &mut Map<String, Value>) {
    let Some(r) = app.session.active().and_then(|d| d.doc.measurement.ruler) else { return };
    let rot = photocraft_engine::analysis_cmds::straighten_angle(&r);
    // A ruler read from a damaged file could hold non-finite ends: keep the 0° default then.
    if !rot.is_finite() {
        return;
    }
    // Rounded here, in f64, to the field's two decimals: `ui.dialog.open` then `ui.dialog.confirm`
    // can run with no frame drawn between them, and only a drawn frame rounds (#13067).
    let scale = 10f64.powi(ARBITRARY_ANGLE_DECIMALS.min(6) as i32);
    fields.insert("angle".into(), json!((rot.abs() * scale).round() / scale));
    fields.insert("direction".into(), json!(if rot < 0.0 { "ccw" } else { "cw" }));
}

/// Warp Text edits the type layers it opened on (the selected ones, or the one being edited) and
/// starts from the warp the shown layer has, or None, never from remembered values (#218).
fn warp_defaults(app: &PhotocraftApp, fields: &mut Map<String, Value>) {
    if let Some(Value::Object(targets)) = crate::type_tool::formatting_params(app) {
        fields.extend(targets);
    }
    let warp = crate::type_tool::target_text(app).and_then(|t| t.warp.clone());
    let w = warp.unwrap_or(photocraft_doc::text::TextWarp {
        style: "warpNone".into(),
        value: 50.0,
        horizontal_distortion: 0.0,
        vertical_distortion: 0.0,
        horizontal: true,
        ..Default::default()
    });
    // A style without a short id (from a PSD) shows as None. The layer's values show once a style is picked.
    // A Cylinder shows as itself, so OK without a change keeps it (#28577).
    let style = if photocraft_text::warp::is_cylinder(&w) { "cylinder" } else { photocraft_text::warp::short_style(&w.style).unwrap_or("none") };
    fields.insert("style".into(), json!(style));
    fields.insert("bend".into(), json!(w.value));
    fields.insert("horizontalDistortion".into(), json!(w.horizontal_distortion));
    fields.insert("verticalDistortion".into(), json!(w.vertical_distortion));
    fields.insert("orientation".into(), json!(if w.horizontal { "horizontal" } else { "vertical" }));
}

/// Whether `command` is Global Light with no document open: that form sets the light for new documents and has no
/// Preview box, as there is no canvas to preview on (#14674).
pub(crate) fn global_light_without_document(app: &PhotocraftApp, command: &str) -> bool {
    command == GLOBAL_LIGHT && app.session.active().is_none()
}

/// Global Light reflects the active document's current shared lighting, or the new-document default when none is open.
fn global_light_defaults(app: &PhotocraftApp, fields: &mut Map<String, Value>) {
    let light = match app.session.active() {
        Some(st) => st.doc.global_light,
        // Without an open document, Photoshop shows the smaller default-setting variant without Preview
        // (`global_light_without_document`).
        None => app.session.prefs().global_light,
    };
    fields.insert("angle".into(), json!(light.angle));
    fields.insert("altitude".into(), json!(light.altitude));
}

/// Proof Setup reflects the active document's current proofing condition, never remembered values.
fn proof_setup_defaults(app: &PhotocraftApp, fields: &mut Map<String, Value>) {
    let Some(st) = app.session.active() else { return };
    let pv = app.session.color().proof(st.doc.id);
    fields.insert("profile".into(), json!(proof_setup_profile(app)));
    fields.insert("intent".into(), json!(pv.setup.intent.id()));
    fields.insert("bpc".into(), json!(pv.setup.bpc));
    fields.insert("simulatePaper".into(), json!(pv.setup.simulate_paper));
}

/// The profile of the active document's proof setup as Proof Setup's menu lists it: a built-in by
/// its own id and the working spaces by their menu ids, whichever spelling the command was given.
fn proof_setup_profile(app: &PhotocraftApp) -> Option<String> {
    let st = app.session.active()?;
    let name = app.session.color().proof(st.doc.id).setup.name;
    Some(match name.as_str() {
        // `working` and `default` are Working CMYK here: the command resolves them for a CMYK proof.
        "workingCmyk" | "working" | "default" => "working-cmyk".to_owned(),
        "workingGray" => "working-gray".to_owned(),
        other => craft::cms::Builtin::from_id(other).map_or(name.clone(), |b| b.id().to_owned()),
    })
}

/// The active document's proof setup profile as [`proof_setup_profile`] lists it, labelled with the description of
/// the profile the setup proofs to, which it holds in memory: no file is read for it. A working RGB space reads
/// "Working RGB - <profile>" like the leading entries.
fn proof_setup_kept(app: &PhotocraftApp) -> Option<(String, Label)> {
    let st = app.session.active()?;
    let setup = app.session.color().proof(st.doc.id).setup;
    let id = proof_setup_profile(app)?;
    let description = if setup.profile.description.is_empty() { id.clone() } else { setup.profile.description.clone() };
    let label = match setup.name.as_str() {
        "working-rgb" | "workingRgb" => Label::from(crate::i18n::fmt(tl!("Working RGB - {profile}"), &[("profile", &description)])),
        _ => Label::from(description),
    };
    Some((id, label))
}

/// Proof Setup's first entries, Working CMYK, Working Gray and Document Profile, each followed by
/// the name of the profile it stands for now: the one the command resolves it to (#27936).
fn proof_leading(app: &PhotocraftApp, installed: &[InstalledProfile]) -> Vec<(String, Label)> {
    let doc = app.session.active().map(|st| &*st.doc);
    let captions = [tl!("Working CMYK - {profile}"), tl!("Working Gray - {profile}"), tl!("Document Profile - {profile}")];
    rows::PROOF_LEADING
        .into_iter()
        .zip(captions)
        .map(|(id, caption)| (id.to_owned(), Label::from(crate::i18n::fmt(caption, &[("profile", &proof_leading_name(app, id, doc, installed))]))))
        .collect()
}

/// The name of the profile Proof Setup's leading entry `id` stands for. A working space set to a file is named by its
/// installed entry, or else by its file name, without reading the file: opening the dialog reads no profile, and the
/// command reads it at OK under the caller's file access.
fn proof_leading_name(app: &PhotocraftApp, id: &str, doc: Option<&Document>, installed: &[InstalledProfile]) -> String {
    let color = app.session.color();
    if color.working_reads_file(Some(id), photocraft_color::ColorMode::Cmyk) {
        let mode = if id == "working-gray" { photocraft_color::ColorMode::Grayscale } else { photocraft_color::ColorMode::Cmyk };
        let spec = color.working_space_spec(mode).unwrap_or_default();
        // A file that is gone resolves to the built-in default, so the entry is named after that.
        if !std::path::Path::new(spec).is_file() {
            return photocraft_engine::color_cmds::working_profile(mode).description.clone();
        }
        return installed.iter().find(|i| i.path == spec).map_or_else(
            || std::path::Path::new(spec).file_stem().map_or_else(|| spec.to_owned(), |s| s.to_string_lossy().into_owned()),
            |i| i.description.clone(),
        );
    }
    color.resolve(id, doc, Some(photocraft_color::ColorMode::Cmyk)).map(|p| p.description.clone()).unwrap_or_default()
}

/// Light and blur directions and the Lens Correction rotation use the shared angle dial.
/// Other rotations (Twirl, Rotate Arbitrary, Crop, the Blur Gallery shapes) and angles with
/// another zero (Flame's points up) keep the slider.
/// Emboss and Oil Paint draw their own dial and field ([`emboss_angle`]).
const ANGLE_DIAL: &[&str] = &[MOTION_BLUR, "filter.render.lightingEffects", "filter.render.relight", "layer.layerStyle.globalLight", "filter.lensCorrection"];

fn uses_angle_dial(command: &str, key: &str) -> bool {
    key == "angle" && ANGLE_DIAL.contains(&command)
}

/// Give the angle row its dial when the command has one.
fn angle_row(command: &str, mut p: Param) -> Param {
    let ParamKind::Range { min, max, default, .. } = p.kind else { return p };
    if emboss_angle::draws(command) && p.key == "angle" {
        return emboss_angle::param(command, p.label, min, max, default);
    }
    if !uses_angle_dial(command, &p.key) {
        return p;
    }
    let kind = match command {
        "layer.layerStyle.globalLight" => ParamKind::angle_in(min, max, default, 0),
        "filter.lensCorrection" => {
            // The later range-row unit pass does not visit dials.
            p.kind = ParamKind::angle_in(min, max, default, 2);
            return p.unit(UnitKind::Degrees);
        }
        _ => ParamKind::angle(default),
    };
    Param::new(p.key, p.label, kind)
}

/// What OK on an edited smart filter runs (`smart_ui::confirm_command`).
const SMART_FILTER_SET_PARAMS: &str = "layer.smartFilter.setParams";

/// User-facing params (strip the private `__` keys).
pub fn params_of(f: &Map<String, Value>) -> Value {
    // A document picker left at "None" (-1) means "not given".
    let unset = |k: &str, v: &Value| k == "mapDocument" && v.as_i64() == Some(-1);
    Value::Object(f.iter().filter(|(k, v)| !k.starts_with("__") && !unset(k, v)).map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// The EXR Parts form displays a filename without an editable value. Both authorization and
/// execution use the full path captured when the user chose the file.
pub(crate) fn with_exr_parts_source(app: &PhotocraftApp, command: &str, mut params: Value) -> Value {
    if command == "file.openExrParts"
        && let Some(path) = crate::dialogs::params::captured(app, command).get("path").and_then(Value::as_str)
    {
        params["path"] = json!(path);
    }
    params
}

/// Frame from Layers' dialog opens at the layers' bounds. A size left there is not sent, so a recorded step fits the
/// layers it plays on and saves to .atn, which doesn't record the size (#21724).
fn without_unchanged_frame_size(app: &PhotocraftApp, command: &str, mut params: Value) -> Value {
    if command != "layer.new.frameFromLayers" {
        return params;
    }
    let Ok((_, bounds)) = photocraft_engine::frame_cmds::from_layers_defaults(&app.session, &params) else { return params };
    if let Some(map) = params.as_object_mut() {
        for (key, size) in [("width", bounds.width()), ("height", bounds.height())] {
            if map.get(key).and_then(Value::as_f64) == Some(f64::from(size)) {
                map.remove(key);
            }
        }
    }
    params
}

/// Runs the confirmed dialog of `command`: the command with the dialog's parameters, then settles
/// the filter preview and the playing action, and remembers the values on success.
pub(crate) fn run_command(app: &mut PhotocraftApp, ctx: &egui::Context, command: &str, mut result: ParamResult) -> Result<Value, String> {
    let dialog = result.id;
    if crate::actions::record_again::owns_dialog(app, dialog) {
        let key = &result.key;
        let mut params = command_params(key, &result.fields);
        crate::menus::drop_unchanged_frame_size(key, &crate::dialogs::params::captured(app, key), &mut params);
        let params = with_exr_parts_source(app, key, params);
        let params = crate::actions::playback_params(app, key, &result.fields, params);
        let params = crate::dialogs::convert_profile_smart_alert::with_recorded(app, key, params);
        return crate::actions::record_again::confirm(app, dialog, key, params);
    }
    // PLAN: `token_of`, `abandoned`, `resume`, `run_step_dialog` and `authorize_panel_preview` are assumed re-exported at `crate::actions` (panels-w32).
    let token = crate::actions::token_of(app, dialog);
    if command == MATCH_COLOR && result.fields.contains(MATCH_COLOR_SELECTIONS) {
        // A nested dialog can change the selection and return to OK without drawing another frame.
        let (selections, target_selected) = match_color_selection_state(&app.session);
        result.fields.set(MATCH_COLOR_SELECTIONS, FieldValue::Json(selections));
        result.fields.set(MATCH_COLOR_TARGET_SELECTED, target_selected);
    }
    let mut params = without_unchanged_frame_size(app, command, command_params(command, &result.fields));
    let captured = crate::dialogs::params::captured(app, command);
    crate::menus::drop_unchanged_frame_size(command, &captured, &mut params);
    let params = with_exr_parts_source(app, command, params);
    let params = crate::actions::playback_params(app, command, &result.fields, params);
    let params = crate::dialogs::convert_profile_smart_alert::with_recorded(app, command, params);
    if let Err(error) = crate::actions::authorize_panel_preview(app, dialog, command, &params) {
        app.filter_preview = None;
        abandon(app, token);
        return Err(error);
    }
    if command == "edit.convertToProfile" {
        let asks = photocraft_engine::color_cmds::convert_profile_needs_adjustment_warning(&app.session, &params).map_err(|error| error.to_string());
        match asks {
            Ok(true) => {
                let outcome = super::convert_profile_adjustment_alert::open(app, result, params, captured, token);
                if outcome.is_err() {
                    app.filter_preview = None;
                    abandon(app, token);
                }
                return outcome;
            }
            Err(error) => {
                app.filter_preview = None;
                abandon(app, token);
                return Err(error);
            }
            Ok(false) => {}
        }
    }
    if needs_displace_map(command, &params) {
        app.filter_preview = None;
        let outcome = ask_displace_map(app, command.to_owned(), result);
        if outcome.is_err() {
            abandon(app, token);
        } else {
            // Cancel and an unavailable picker finish before the Displace callback runs. Observe
            // the whole file-dialog result, including those exits.
            app.after_file_dialog(move |app, outcome| {
                if outcome.is_err() {
                    abandon(app, token);
                }
                outcome
            });
        }
        return outcome;
    }
    finish(app, ctx, command, params, &captured, &result, token)
}

#[cfg(test)]
#[path = "../define_brush_empty_area_tests.rs"]
mod define_brush_empty_area_tests;

/// The `ParamFamily::run` of the generic filter family: runs the confirmed dialog under its own key
/// and shows a notice or a command-specific alert if it fails.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    use photocraft_engine::brush_cmds::EMPTY_BRUSH_AREA;
    use photocraft_engine::pattern_cmds::EMPTY_AREA_ERROR;

    let command = result.key.clone();
    if let Err(error) = run_command(app, ctx, &command, result) {
        if command == "edit.defineBrushPreset" && error == EMPTY_BRUSH_AREA {
            crate::dialogs::alerts::alert(app, tl!(EMPTY_BRUSH_AREA));
        } else if command == "edit.definePattern" && error.contains(EMPTY_AREA_ERROR) {
            // The failed run put the error in the status bar; the alert that says it takes its place.
            app.ui.status.clear();
            app.ui.status_error = false;
            crate::dialogs::alerts::alert(app, tl!(EMPTY_AREA_ERROR));
        } else if !auto_align_no_match(app, &command, &error) {
            // The status and the notice say it in the interface language; the command's own error stays English.
            crate::notices::error(app, crate::app::refusal_status(&error));
        }
    }
}

/// After OK ran `cmd` with `params`: a filter that runs as a background job (`running`) keeps its
/// preview on screen until the job lands (`canvas::committed_filter_preview`) instead of flashing
/// the unfiltered image; otherwise the preview goes. Clouds at seed 0 showed no preview
/// ([`draws_new_clouds`]), so a preview kept from an earlier seed never stands in for its new clouds.
/// A smart-filter edit runs `layer.smartFilter.setParams` and keeps its preview.
fn settle_preview(app: &mut PhotocraftApp, cmd: &str, params: &Value, running: bool) {
    match app.filter_preview.as_mut() {
        Some(p) if running && !draws_new_clouds(cmd, || params.clone()) => p.committing = true,
        _ => app.filter_preview = None,
    }
}

/// The "Don't show again" key of Auto-Align's no-match alert.
pub(crate) const AUTO_ALIGN_NO_MATCH: &str = "autoAlignNoMatch";

/// What Auto-Align's no-match alert says (#16708): why nothing was aligned and how much the images should overlap. The
/// engine error ([`photocraft_engine::photo_cmds::NO_DETAIL`]) stays as it is for CLI, MCP and script callers.
pub(crate) fn auto_align_no_match_message() -> &'static str {
    tl!("The layers don't overlap enough to find an alignment. Images meant to be aligned should overlap by about 40%.")
}

/// Auto-Align Layers from the menu finding nothing to align (#14200): an information alert with OK and "Don't show
/// again" (off), instead of a notice. Once the box was ticked, the message shows in the status bar only. Engine, CLI and
/// MCP callers still get the error. Returns whether the failure was this one.
fn auto_align_no_match(app: &mut PhotocraftApp, command: &str, error: &str) -> bool {
    use photocraft_engine::photo_cmds::NO_DETAIL;
    if command != "edit.autoAlignLayers" || !error.ends_with(NO_DETAIL) {
        return false;
    }
    let message = auto_align_no_match_message();
    if crate::dialogs::alerts::info_once(app, message, AUTO_ALIGN_NO_MATCH).is_none() {
        app.ui.status = message.to_owned();
        app.ui.status_error = true;
    }
    true
}

/// Lets the playing action drop the step of a dialog that did not run.
pub(super) fn abandon(app: &mut PhotocraftApp, token: Option<u64>) {
    if let Some(token) = token {
        crate::actions::abandoned(app, token);
    }
}

/// The tail of [`run_command`], shared with the Displace map answer: the smart-filter edit, the
/// command, its preview and the action's next step.
pub(super) fn finish(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    command: &str,
    params: Value,
    captured: &Value,
    result: &ParamResult,
    token: Option<u64>,
) -> Result<Value, String> {
    let mut params = params;
    if command == super::calculations_ui::COMMAND
        && let Err(error) = crate::view_cmds::dialogs::resolve_calculations_sources(app, captured, &mut params)
    {
        app.filter_preview = None;
        abandon(app, token);
        return Err(error);
    }
    if let Err(error) = crate::view_cmds::dialogs::add_selected_comp(app, command, &mut params) {
        app.filter_preview = None;
        abandon(app, token);
        return Err(error);
    }
    let (cmd, params) = match crate::smart_ui::confirm_command(app, captured, command.to_owned(), params) {
        Ok(edit) => edit,
        Err(error) => {
            app.filter_preview = None;
            abandon(app, token);
            return Err(error);
        }
    };
    // Convert to Profile with a smart object asks whether to rasterize it before anything runs (#14265). A step of a
    // playing action keeps its recorded parameters and never asks.
    if cmd == CONVERT_PROFILE && token.is_none() && crate::dialogs::convert_profile_smart_alert::asks(app, &params) {
        // Refused while another question is open: nothing is remembered, and the reply says so.
        crate::dialogs::convert_profile_smart_alert::open(app, params)?;
        app.filter_preview = None;
        result.remember(ctx);
        return Ok(json!({"asked": "rasterizeSmartObjects"}));
    }
    // Calculations keeps its values for the document it ran on, which a New Document result is not (#14531); Apply
    // Image its Source document (#14487).
    let opened_on = app.session.active().map(|st| st.doc.id);
    let previous_brush = if cmd == "edit.defineBrushPreset" && token.is_none() { crate::paint_mouse::brush_before_define(app) } else { None };
    let held_flatten = (cmd == CONVERT_PROFILE && result.fields.bool(CONVERT_FLATTEN_ENABLED) == Some(false))
        .then(|| app.session.prefs().dialogs.get(CONVERT_PROFILE).and_then(|memory| memory.get("flatten")).cloned());
    // The shared form memory must retain the last successful interactive Batch output until
    // this run finishes. A recorded step editor must never change it.
    let held_batch_output = (cmd == BATCH_COMMAND).then(|| saved_batch_output(ctx));
    // Crystallize's size likewise: a cancelled or failed job must not change what the dialog opens with (#27720).
    let held_size = (cmd == "filter.pixelate.crystallize").then(|| saved_field(ctx, &cmd, "cellSize"));
    // So do the settings of the filters of [`SEED_NOT_REMEMBERED`] (#32465, #29822, #31661, #32176, #30880).
    let held_settings = held_settings(app, ctx, &cmd);
    app.session.begin_dialog_run(&cmd);
    let outcome = crate::actions::run_step_dialog(app, result.id, &cmd, params.clone());
    app.session.end_dialog_run();
    if outcome.is_ok()
        && let Some(before) = held_flatten
    {
        restore_convert_flatten_memory(app, before);
    }
    if let Ok(r) = &outcome {
        if let Some(previous) = previous_brush {
            crate::paint_mouse::select_defined_brush(app, previous);
        }
        report_file_errors(app, command, r);
        crate::view_cmds::dialogs::photomerge_landed(app, &cmd, r);
        if command == "file.openExrParts"
            && let Some(path) = params["path"].as_str()
        {
            let name = crate::file_open::display_name(path);
            let what = crate::i18n::fmt(tl!("Opened {name}"), &[("name", &name)]);
            crate::notices::io_result_warnings(app, r, &what);
        }
    }
    if outcome.is_ok()
        && cmd == "image.calculations"
        && let Some(doc) = opened_on
    {
        crate::view_cmds::dialogs::calculations_confirmed(app, doc, captured, &result.fields);
    }
    // Apply Image keeps the Source document of the last OK on the target it ran on (#14487).
    if outcome.is_ok()
        && cmd == "image.applyImage"
        && let Some(doc) = opened_on
    {
        crate::view_cmds::dialogs::apply_image_confirmed(app, doc, &result.fields);
    }
    if outcome.is_ok()
        && cmd == rows::LENS_BLUR
        && token.is_none()
        && let Some(doc) = opened_on
    {
        rows::remember_lens_blur_source(app, doc, &result.fields);
    }
    // Folder batches return Ok with per-file errors too; only a fully successful run replaces menu settings.
    if cmd == super::lens_batch_ui::COMMAND && outcome.as_ref().is_ok_and(|r| r.get("errors").and_then(Value::as_array).is_some_and(Vec::is_empty)) {
        crate::view_cmds::dialogs::lens_batch_confirmed(app, &result.fields);
    }
    let running =
        app.session.active().is_some_and(|st| app.filter_preview.as_ref().is_some_and(|p| p.key.doc == st.doc.id) && app.session.job_on(st.doc.id).is_some());
    settle_preview(app, &cmd, &params, outcome.is_ok() && running);
    // A finished Layer Comps to Files says so (#13953); scripts get the reply and no alert. What a file could not hold
    // (a PNG-8 not interlaced, spot plates a PDF with JPEG encoding leaves out) is reported as well (#13949).
    if let Ok(r) = &outcome
        && cmd == "file.export.layerCompsToFiles"
    {
        crate::dialogs::alerts::alert(app, tl!("Layer Comps To Files was successful."));
        let label = photocraft_engine::commands::find(&cmd).map_or("Command", |c| c.label);
        let what = crate::i18n::t(label).trim_end_matches('…').to_string();
        crate::notices::io_result_warnings(app, r, &what);
    }
    // A finished Artboards to PDF says so, the destination on a second line (#13657); scripts get the reply and no alert.
    if cmd == "file.export.artboardsToPdf"
        && let Ok(reply) = &outcome
    {
        let dir = params.get("dir").and_then(Value::as_str).unwrap_or_default();
        let mut message = format!("{}\n{dir}", tl!("Artboards To PDF was successful."));
        // A document without a profile has nothing to leave out, so it gets no note (#13653).
        if reply["iccOmitted"] == true {
            message.push('\n');
            message.push_str(tl!("The document's ICC profile could not be embedded in the PDF."));
        }
        crate::dialogs::alerts::alert(app, message);
    }
    // Conditional Mode Change keeps the settings of a run that converted the document, before the playing action resumes
    // and can fail after the conversion.
    if let Ok(r) = &outcome
        && cmd == super::conditional_mode_change_dialog::COMMAND
    {
        super::conditional_mode_change_dialog::remember(app, &params, r);
    }
    // A droplet saved without a drop launcher that works says why (#25039); scripts read `shimWarning`.
    if let Ok(r) = &outcome
        && cmd == "file.automate.createDroplet"
        && token.is_none()
        && let Some(warning) = r.get("shimWarning").and_then(Value::as_str)
    {
        crate::dialogs::alerts::show(app, craft::ui::dialog::Alert::new(tl!("Create Droplet"), warning.to_owned()));
    }
    // Warn after OK in Feather when no pixel stays more than half selected, leaving the outline invisible (#29830).
    if let Ok(r) = &outcome
        && cmd == "select.modify.feather"
        && token.is_none()
        && r.get("noPixelsAbove50Percent").and_then(Value::as_bool) == Some(true)
    {
        crate::dialogs::alerts::alert(app, tl!("No pixels are more than 50% selected. The selection edges will not be visible."));
    }
    if outcome.is_ok() && cmd == "view.newGuideLayout" {
        app.ui.view.guide_layout = params;
    }
    // Both New Artboard dialogs select the tool for the new board (#14579, #25789). Playing actions keep the current tool.
    if outcome.is_ok() && token.is_none() && matches!(cmd.as_str(), "layer.new.artboard" | "layer.new.artboardFromLayers") {
        crate::tool_memory::select(app, crate::state::Tool::Artboard);
    }
    if outcome.is_ok() {
        if cmd == "edit.defineBrushPreset" && token.is_none() && app.ui.tool == crate::state::Tool::Eraser && app.ui.tool_options.eraser_mode == "block" {
            // Block ignores the sampled tip. Brush mode uses it and starts a fresh stroke sequence.
            crate::canvas::strokes::set_eraser_mode(app, "brush");
        }
        remember_keeping_color_noise(app, ctx, &cmd, result, captured);
        // A step dialog of a playing action holds no smart-filter target (Lens Blur's holds its document); a smart filter's
        // own edit stays unsaved.
        if token.is_some() && captured.get("index").is_none() {
            remember_recorded_blur(app, ctx, command, result);
        }
        // Put back while the job runs: `remember_runs` stores the size when it lands.
        if let (Some(before), Ok(reply)) = (held_size, &outcome)
            && crate::jobs_ui::pending_job(reply).is_some()
        {
            restore_field(ctx, &cmd, "cellSize", before);
        }
        if let Ok(reply) = &outcome
            && crate::jobs_ui::pending_job(reply).is_some()
        {
            for (field, before) in held_settings {
                restore_field(ctx, &cmd, &field, before);
            }
        }
        if cmd == DIFFUSE
            && let Ok(reply) = &outcome
        {
            remember_diffuse_preview(app, reply);
        }
        if let (Some(before), Ok(reply)) = (held_batch_output, &outcome) {
            let pending = reply.get("pending").and_then(Value::as_bool) == Some(true);
            if token.is_some() || pending || !batch_output_completed(reply) {
                restore_batch_output(ctx, before);
            }
            if token.is_none()
                && pending
                && let Some(output) = result.fields.get("output").cloned()
            {
                if let Some(id) = crate::jobs_ui::pending_job(reply) {
                    app.jobs.batch_folder_jobs.push((id, output));
                } else if app.session.opened_batch_question().is_some() {
                    app.jobs.opened_batch_folder = Some(output);
                }
            }
        }
        // A step dialog of a playing action: the action continues after it.
        if let Some(token) = token {
            crate::actions::resume(app, token)?;
        }
    } else {
        abandon(app, token);
    }
    outcome
}

const BATCH_COMMAND: &str = "file.automate.batch";

/// The Output Folder the interactive Batch form remembered, if any.
fn saved_batch_output(ctx: &egui::Context) -> Option<FieldValue> {
    saved_field(ctx, BATCH_COMMAND, "output")
}

/// What the dialog of `command` remembers for each setting a run of it takes over, before an OK stores the dialog's own:
/// the fields of a filter of [`SEED_NOT_REMEMBERED`] but its seed. Empty for any other command.
fn held_settings(app: &mut PhotocraftApp, ctx: &egui::Context, command: &str) -> Vec<(String, Option<FieldValue>)> {
    let Some(spec) = photocraft_engine::commands::find(command).filter(|_| SEED_NOT_REMEMBERED.contains(&command)) else { return Vec::new() };
    params(app, command, spec.params)
        .iter()
        .filter(|p| p.is_remembered() && p.key != "seed")
        .map(|p| (p.key.clone(), saved_field(ctx, command, &p.key)))
        .collect()
}

/// What `command`'s dialog remembers for `field`, if anything.
fn saved_field(ctx: &egui::Context, command: &str, field: &str) -> Option<FieldValue> {
    use craft::ui::runtime::memory::{SaveKey, saved_value};
    let key = SaveKey::named(super::params::memory_scope(command));
    saved_value::<Option<DialogFields>>(ctx, &key)?.get(field).cloned()
}

/// Whether this Batch report can replace the last successful interactive Output Folder.
pub(crate) fn batch_output_completed(reply: &Value) -> bool {
    // Logging errors can still return a terminal report. Keep the prior folder when nothing was
    // written and every attempted input failed; mixed results still produced output.
    let all_failed = reply.get("files").and_then(Value::as_array).is_some_and(Vec::is_empty)
        && reply.get("errors").and_then(Value::as_array).is_some_and(|errors| !errors.is_empty());
    !all_failed
        && reply.get("pending").and_then(Value::as_bool) != Some(true)
        && reply.get("cancelled").and_then(Value::as_bool) != Some(true)
        && reply.get("stopped").is_none_or(Value::is_null)
        && reply.get("errorLogError").is_none_or(Value::is_null)
}

/// Updates just the interactive Output Folder, leaving other form options alone.
pub(crate) fn restore_batch_output(ctx: &egui::Context, before: Option<FieldValue>) {
    restore_field(ctx, BATCH_COMMAND, "output", before);
}

/// Puts back what `command`'s dialog remembered for `field`, leaving its other values alone.
fn restore_field(ctx: &egui::Context, command: &str, field: &str, before: Option<FieldValue>) {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let key = SaveKey::named(super::params::memory_scope(command));
    let Some(mut fields) = saved_value::<Option<DialogFields>>(ctx, &key) else { return };
    match before {
        Some(value) => fields.set(field, value),
        None => {
            fields.remove(field);
        }
    }
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(fields));
}

/// A disabled form sends false, but #14260's committed-command memory must retain the held choice.
/// Restore before the frame can flush preferences; scripts/actions without this form keep their own policy.
fn restore_convert_flatten_memory(app: &mut PhotocraftApp, before: Option<Value>) {
    let Some(memory) = app.session.prefs().dialogs.get(CONVERT_PROFILE).and_then(Value::as_object) else { return };
    if memory.get("flatten") == before.as_ref() {
        return;
    }
    app.session.edit_prefs(|prefs| {
        if let Some(memory) = prefs.dialogs.get_mut(CONVERT_PROFILE).and_then(Value::as_object_mut) {
            match before {
                Some(value) => {
                    memory.insert("flatten".into(), value);
                }
                None => {
                    memory.remove("flatten");
                }
            }
        }
    });
}

/// Batch and the other folder runs (Image Processor, …) go on past a file that fails and list it
/// in their result's `errors`; the status bar and a notice say which files failed and why, so a run
/// that fails on every file isn't silent (#10682). Each file is named by its whole path: files of
/// the same name in different subfolders are told apart.
pub(crate) fn report_file_errors(app: &mut PhotocraftApp, command: &str, r: &Value) {
    let Some(errors) = r.get("errors").and_then(Value::as_array).filter(|e| !e.is_empty()) else { return };
    let lines: Vec<String> = errors
        .iter()
        .map(|e| {
            let file = e.get("file").and_then(Value::as_str).unwrap_or_default();
            format!("{file}: {}", e.get("error").and_then(Value::as_str).unwrap_or_default())
        })
        .collect();
    let label = photocraft_engine::commands::find(command).map_or("Command", |c| c.label);
    let what = crate::i18n::t(label).trim_end_matches('…').to_string();
    // app.run already dispatched Batch completion. Retain its summary (or log-write error) while
    // keeping the per-file detail notice; dispatching completion again would duplicate error notices.
    let completion_status = (command == "file.automate.batch"
        && r.get("pending").and_then(Value::as_bool) != Some(true)
        && r.get("cancelled").and_then(Value::as_bool) != Some(true)
        && (r.get("errorLogError").and_then(Value::as_str).is_some() || r.get("errorLog").and_then(Value::as_str).is_some_and(|path| !path.trim().is_empty())))
    .then(|| app.ui.status.clone());
    crate::notices::file_failures(app, &what, &lines);
    if let Some(status) = completion_status {
        app.ui.status = status;
    }
}

/// Filter › Distort › Displace confirmed with no map: no open document picked and no path typed
/// (#5806). Photoshop asks for the displacement map file after OK; so does PhotoCraft.
pub(crate) fn needs_displace_map(command: &str, params: &Value) -> bool {
    command == "filter.distort.displace"
        && params.get("mapPath").and_then(Value::as_str).is_none_or(|p| p.trim().is_empty())
        && params.get("mapDocument").and_then(Value::as_i64).is_none_or(|i| i < 0)
}

/// Asks for the displacement map, then runs Displace with the dialog's values and that file, as
/// OK in a dialog that had one would (smart filters included). Cancel applies nothing. In the
/// browser the picker gives contents, not a path the filter can read: the map has to be opened
/// as a document and picked as Map Document there. It displaces the document that asked, even
/// when another one was activated while the picker was open.
pub(crate) fn ask_displace_map(app: &mut PhotocraftApp, command: String, result: ParamResult) -> Result<Value, String> {
    let doc = app.active_doc_id()?;
    let token = crate::actions::token_of(app, result.id);
    let captured = crate::dialogs::params::captured(app, &command);
    let request = PickRequest::open("displacementMap").title(tl!("Choose a displacement map"));
    app.ask_file(request, move |app, picked| {
        let path = match picked {
            Picked::Paths(paths) => paths.into_iter().next().ok_or("no displacement map was chosen")?,
            Picked::Saved { .. } => return Err(crate::file_dialog::UNEXPECTED.into()),
            Picked::Cancelled | Picked::Downloaded(_) => return Err(crate::file_dialog::CANCELLED.into()),
            Picked::Unavailable(error) | Picked::Failed(error) => return Err(error),
            Picked::Contents(_) => return Err("open the displacement map as a document, then choose it as the Map Document".into()),
        };
        let mut params = command_params(&command, &result.fields);
        if let Some(object) = params.as_object_mut() {
            object.insert("mapPath".into(), json!(path));
        }
        app.refocus(doc)?;
        let ctx = app.ctx().clone();
        finish(app, &ctx, &command, params, &captured, &result, token)
    })
}

/// Whether the area Picture Frame draws in is too small for it on a copy of `doc` reduced by `k`. The selection is
/// reduced the way [`crate::proxy::proxy_document`] reduces it (nearest neighbour keeps fewer pixels than its bounds
/// divided by `k`), so the check and the run on the copy see one area.
fn too_small_reduced(doc: &Document, k: u32) -> bool {
    let k = k.max(1);
    let canvas = photocraft_geom::Rect::from_size(photocraft_doc::Size::new(doc.size.width.div_ceil(k), doc.size.height.div_ceil(k)));
    let area = doc.selection.as_ref().map_or(canvas, |sel| canvas.intersect(&crate::proxy::downsample(sel, k).content_bounds()));
    area.width().min(area.height()) < photocraft_engine::render_cmds::PICTURE_FRAME_MIN_SIDE
}

/// Compute a preview document: run `command` with `params` on the proxy (scaled) copy of `doc`.
pub fn preview_document(doc: &Document, active: Option<photocraft_doc::LayerId>, command: &str, params: &Value, k: u32) -> Option<Document> {
    preview_document_with(doc, active, command, params, k, None)
}

/// [`preview_document`] whose filter stops early, giving `None`, once `cancel` is cancelled
/// (a preview superseded by newer dialog values).
pub fn preview_document_with(
    doc: &Document,
    active: Option<photocraft_doc::LayerId>,
    command: &str,
    params: &Value,
    k: u32,
    cancel: Option<&photocraft_engine::jobs::JobCtx>,
) -> Option<Document> {
    preview_document_for_target(
        doc,
        active,
        command,
        params,
        k,
        cancel,
        photocraft_engine::channel_cmds::ChannelTarget::Composite,
        &[],
        &ColorSettings::default(),
        None,
    )
}

/// Run the preview with the same pixel target as the final command, including individual channels.
/// `documents` are the open documents in session order: document params (Match Color's Source,
/// Displace's map) index into them. `color` is the app's Edit › Color Settings: Assign and Convert
/// to Profile's `working` is the working space chosen there, not the built-in default.
/// `tool_colors` carries the caller's working-space foreground/background values; standalone
/// previews without a session use the engine's default tool colors.
#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_document_for_target(
    doc: &Document,
    active: Option<photocraft_doc::LayerId>,
    command: &str,
    params: &Value,
    k: u32,
    cancel: Option<&photocraft_engine::jobs::JobCtx>,
    target: photocraft_engine::channel_cmds::ChannelTarget,
    documents: &[Arc<Document>],
    color: &ColorSettings,
    tool_colors: Option<([f32; 4], [f32; 4])>,
) -> Option<Document> {
    // Warp Text renders the type again from the layer model (font size, position), which a
    // reduced proxy doesn't scale: it runs at full size and the result is reduced (#218).
    // Round Corners' radius is in document pixels of a path the proxy does not scale, so it runs at full size too.
    // Picture Frame refuses an area under its smallest side, which the reduced copy of a larger one can be (#31608).
    let full_size = command == "type.warpText" || command == "shape.roundCorners" || (command == PICTURE_FRAME && too_small_reduced(doc, k));
    let (run_k, reduce_k) = if full_size { (1, k) } else { (k, 1) };
    let mut proxy = crate::proxy::proxy_document(doc, run_k);
    // Color Settings is not run on the copy: it changes no pixels, and its run sets process-wide state (the text
    // gamma, the spot dot gain) that a preview must not touch (#14230).
    if command == COLOR_SETTINGS_COMMAND {
        return color_settings_preview(proxy, params, color);
    }
    let mut p = params.clone();
    // Round Corners' preview names the layers OK rounds (`layers`, set by the canvas preview).
    let round_corner_layers: Option<Vec<u64>> = if command == "shape.roundCorners" && p.get("layer").is_none_or(Value::is_null) {
        p.as_object_mut().and_then(|o| o.remove("layers")).and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()))
    } else {
        None
    };
    if is_smart_edit(command) {
        let layer = match params.get("layer") {
            Some(id) => photocraft_doc::LayerId(id.as_u64()?),
            None => active?,
        };
        let index = usize::try_from(params.get("index")?.as_u64()?).ok()?;
        let photocraft_doc::LayerContent::Smart(sm) = &mut proxy.layer_mut(layer)?.content else { return None };
        // Blending Options shows the stack up to the edited filter: the filters above it are off while its dialog
        // is open and render again once it closes (#26617).
        if command == "layer.smartFilter.blendingOptions" {
            let enabled = sm.filters_enabled;
            for above in sm.smart_filters.iter_mut().skip(index.saturating_add(1)) {
                // OK refuses the edit over a visible filter this build cannot render: no preview of an edit OK
                // will not make, as before the filters above were left out.
                if enabled && above.visible && photocraft_engine::commands::find(&above.command).is_none() {
                    return None;
                }
                above.visible = false;
            }
        }
        // Proxy_document scales the cache, placement and shared mask (#5766). Editing a filter
        // re-renders its source: scale every filter's lengths and the mask's feather as well.
        if run_k > 1 {
            if let Some(mask) = &mut sm.filter_mask {
                mask.feather /= run_k as f32;
            }
            for f in &mut sm.smart_filters {
                scale_preview_params(&f.command, &mut f.params, run_k);
            }
            if command == "layer.smartFilter.setParams" {
                let f = sm.smart_filters.get(index)?;
                scale_preview_params(&f.command, p.get_mut("params")?, run_k);
            }
        }
    } else {
        scale_preview_params(command, &mut p, run_k);
    }
    let mut s = photocraft_engine::Session::new();
    s.color_mut().settings = color.clone();
    let take_colors = |tools: &mut photocraft_engine::ToolState| {
        if let Some((foreground, background)) = tool_colors {
            tools.foreground = foreground;
            tools.background = background;
        }
    };
    take_colors(&mut s.tools);
    s.set_inline_job_ctx(cancel.cloned());
    let doc_id = proxy.id;
    // A locked position was asked about when the dialog opened, and OK asks again. This copy doesn't know which text is
    // being edited, which passes the lock, so it shows the warp without asking (#32434).
    if command == "type.warpText" {
        let locked: Vec<_> = proxy.walk().iter().filter(|(_, _, l)| l.locks.position).map(|(_, _, l)| l.id).collect();
        for id in locked {
            proxy.layer_mut(id)?.locks.position = false;
        }
    }
    s.add_document(proxy, None);
    // Bitmap's Output resolution resamples the image: the preview keeps the canvas's size and
    // resolution, so its dots and halftone screen show at their printed size (#5559).
    if command == crate::bitmap_dialog::COMMAND
        && let Some(o) = p.as_object_mut()
    {
        o.remove("resolution");
    }
    add_source_documents(&mut s, doc_id, command, &mut p, documents, run_k);
    if let Some(id) = active {
        s.select_layer(id).ok()?;
    }
    s.active_mut()?.channel_view.target = target;
    // The composite of a Multichannel document is every ink, for the filters that run on them all (#27246). A document
    // with a layer of pixels keeps its ordinary target and the live swatches: OK filters that layer (#32178).
    if target == photocraft_engine::channel_cmds::ChannelTarget::Composite
        && photocraft_engine::channel_cmds::is_ink_filter(command)
        && s.active().is_some_and(|st| st.doc.is_multichannel_inks_only() && st.doc.quick_mask.is_none())
    {
        s.execute("channel.target", json!({"channel": "composite"})).ok()?;
        // Every ink together has a pair of colours of its own (#28469), which this session only has the default of.
        take_colors(&mut s.tools);
        // A lone ink has no composite row. The channel picker maps Composite to
        // Alpha(0), but the preview must retain the intent of the original request.
        if photocraft_engine::channel_cmds::ink_tone_filter(command)
            && let Some(st) = s.active_mut()
            && st.doc.channels.len() == 1
            && st.doc.channels[0].spot.is_some()
        {
            st.channel_view.all_inks = true;
        }
    }
    if let Some(ids) = round_corner_layers {
        // The session above selects the active layer alone: select the layers OK sees, so the one run below
        // refuses (a locked layer among them) or rounds all of them, as OK does. The active layer stays
        // selected, whatever its kind, or restoring would collapse the selection to it alone.
        let mut ids: Vec<photocraft_doc::LayerId> = ids.into_iter().map(photocraft_doc::LayerId).collect();
        if let Some(id) = active.filter(|id| !ids.contains(id)) {
            ids.push(id);
        }
        s.restore_layer_selection(active, &ids, active).ok()?;
    }
    s.execute(command, p).ok()?;
    let result = &s.active()?.doc;
    // Calculations ran as its New Document result: show that channel's values as grey (#14530).
    let new_document = command == crate::dialogs::calculations_ui::COMMAND && params.get("result").and_then(Value::as_str) == Some("newDocument");
    let picture = if new_document { Some(crate::dialogs::calculations_ui::preview_picture(result)?) } else { None };
    Some(crate::proxy::proxy_document(picture.as_ref().unwrap_or(result), reduce_k))
}

/// Color Settings' Preview (#14230): `doc` as the pending settings `params` show it, with `color` the committed ones.
/// The measured case is an untagged RGB 8-bit document, which is shown in the working RGB (#14224): the preview
/// carries the pending working RGB as its profile, so the canvas shows it as OK will. A tagged document keeps its own
/// profile whatever the working space, and 16 and 32-bit, CMYK, Grayscale and the other modes are not measured; they
/// come back as they are, so the canvas keeps today's display. The pixels never change.
fn color_settings_preview(mut doc: Document, params: &Value, color: &ColorSettings) -> Option<Document> {
    use photocraft_engine::color_cmds::ColorExt as _;
    let working_rgb = params.get("workingRgb").and_then(Value::as_str)?;
    if doc.mode != photocraft_doc::ColorMode::Rgb || doc.depth != photocraft_color::SampleType::U8 {
        return None;
    }
    // The pending working RGB and rendering intent (OK checks them together) on a session of its own: nothing
    // global is set.
    let mut s = photocraft_engine::Session::new();
    let intent = params.get("intent").and_then(Value::as_str).map_or_else(|| color.intent.clone(), str::to_owned);
    s.color_mut().settings = ColorSettings { working_rgb: working_rgb.to_owned(), intent, ..color.clone() };
    let shown = s.color().document_profile(&doc);
    // Untagged: the document is shown in the working space, so its profile is the untagged one. A document tagged
    // with that same profile shows the same either way.
    if shown.content_hash() != s.color().untagged_profile(&doc).content_hash() {
        return None;
    }
    doc.icc_profile = Some(shown.to_bytes());
    Some(doc)
}

/// Whether `command` is a Smart Filter edit (its parameters or its blending) rather than a filter run on its own.
fn is_smart_edit(command: &str) -> bool {
    matches!(command, "layer.smartFilter.setParams" | "layer.smartFilter.blendingOptions")
}

/// Each rendered stage constrains the proxy factor. An unscalable filter keeps full-resolution preview. `exact_cells` is
/// false where a full-size preview freezes the page (the web build): see [`planned_factor`].
pub(crate) fn smart_preview_factor(doc: &Document, command: &str, params: &Value, k: u32, exact_cells: bool) -> u32 {
    if !is_smart_edit(command) {
        return planned_factor(command, params, k, exact_cells);
    }
    let Some(layer) = params.get("layer").and_then(Value::as_u64).and_then(|id| doc.layer(photocraft_doc::LayerId(id))) else { return 1 };
    let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { return 1 };
    if !sm.filters_enabled {
        return k;
    }
    // Blending Options hides the filters above the edited one in the preview document (#26617).
    let index = params.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let mut stages = sm.smart_filters.as_slice();
    if command == "layer.smartFilter.blendingOptions"
        && let Some(i) = index
    {
        stages = stages.get(..=i).unwrap_or(stages);
    }
    // The edited filter runs with the parameters the edit leaves it (merged into the stored ones, or replacing
    // them), not with its stored ones: its old settings no longer constrain the factor.
    let edited = index
        .filter(|_| command == "layer.smartFilter.setParams")
        .and_then(|index| sm.smart_filters.get(index).map(|f| (index, f)))
        .zip(params.get("params"))
        .map(|((index, f), new)| {
            let merged = match (&f.params, new) {
                (Value::Object(old), Value::Object(n)) if params.get("replace").and_then(Value::as_bool) != Some(true) => {
                    let mut all = old.clone();
                    all.extend(n.clone());
                    Value::Object(all)
                }
                _ => new.clone(),
            };
            (index, merged)
        });
    // A later stage can lower the factor to one an earlier stage does not accept (Crystallize 20 px, then
    // Pointillize 9 px: 4, then 3, which does not divide 20): go through the stack again until every stage
    // returns the factor it was given (#27718). Each pass only lowers it, so this ends at 1 at the latest.
    let mut factor = k;
    loop {
        let next = stages.iter().enumerate().filter(|(_, f)| f.visible).fold(factor, |k, (i, f)| match &edited {
            Some((index, merged)) if *index == i => planned_factor(&f.command, merged, k, exact_cells),
            _ => planned_factor(&f.command, &f.params, k, exact_cells),
        });
        if next >= factor {
            return factor;
        }
        factor = next;
    }
}

/// Scale the pixel-sized parameters of `command` down by the preview proxy factor `k`, keeping each above its minimum and negative lengths negative.
fn scale_preview_params(command: &str, params: &mut Value, k: u32) {
    if command == photocraft_engine::plugin_cmds::RUN {
        // A plug-in declares its pixel lengths (`"unit": "px"` in its manifest), and only those
        // are scaled: a 12 px shift previewed 4 times too wide at k = 4, and a unitless param that
        // happens to be called `size` or `radius` must not be divided (#7524).
        photocraft_engine::plugin_cmds::scale_for_preview(params, k);
    } else if k > 1
        && let Some(o) = params.as_object_mut()
    {
        let spec = photocraft_engine::commands::find(command).map(|c| Param::parse_list(c.params)).unwrap_or_default();
        for (key, v) in o.iter_mut() {
            if is_pixel_param_of(command, key)
                && let Some(x) = v.as_f64()
            {
                // Match the engine's minimum after scaling (e.g. Box Blur 1, Mosaic 2).
                // Previously its tolerant decoder clamped these; new calls validate first.
                let minimum = spec.iter().find(|p| p.key == key.as_str()).and_then(|p| match &p.kind {
                    ParamKind::Range { min, .. } => Some(*min),
                    _ => None,
                });
                let floor = minimum.unwrap_or(0.0).max(if key == "cellSize" { 1.0 } else { 0.1 });
                // Negative lengths (Offset's left/up shift, Displace's inverted scale) keep their
                // sign: the floor that keeps a radius positive turned them into +0.1 (#2063).
                // Crystallize divides the size it runs, not the stored one (#27718).
                let x = if command == "filter.pixelate.crystallize" && key == "cellSize" && !x.is_nan() { crystallize_cell(x) } else { x };
                let x = x / k as f64;
                *v = json!(if x > 0.0 { x.max(floor) } else { minimum.map_or(x, |m| x.max(m)) });
            }
        }
    }
    // Blur Gallery pins carry their blur in document pixels too.
    if command.starts_with("filter.blurGallery.") {
        crate::blur_pins::scale_for_proxy(params, k);
    }
}

/// The preview session holds only the proxy of the edited document (index 0), so a document param
/// pointing at another open document found nothing there: Match Color's preview with a Source
/// document failed, or matched the image to itself (#4851). Add each referenced document (as a
/// proxy at the same factor) and point the param at its index in the preview session.
fn add_source_documents(s: &mut photocraft_engine::Session, doc_id: photocraft_doc::DocId, command: &str, p: &mut Value, documents: &[Arc<Document>], k: u32) {
    let Some(spec) = photocraft_engine::commands::find(command) else { return };
    let Some(o) = p.as_object_mut() else { return };
    let mut added: Vec<(usize, usize)> = Vec::new();
    let mut remap = |v: &mut Value| {
        let Some(i) = v.as_u64().and_then(|i| usize::try_from(i).ok()) else { return };
        // An index past the open documents stays as given, so the preview fails like OK would.
        let Some(src) = documents.get(i) else { return };
        let at = if src.id == doc_id {
            0
        } else if let Some(&(_, at)) = added.iter().find(|(j, _)| *j == i) {
            at
        } else {
            let at = s.add_document(crate::proxy::proxy_document(src, k), None);
            added.push((i, at));
            at
        };
        *v = json!(at);
    };
    for key in document_keys(spec.params) {
        if let Some(v) = o.get_mut(&key) {
            remap(v);
        }
    }
    if command == crate::dialogs::calculations_ui::COMMAND {
        for source in ["source1", "source2"] {
            if let Some(document) = o.get_mut(source).and_then(|source| source.get_mut("document")) {
                remap(document);
            }
        }
    }
    // A smart filter being edited carries its filter's params one level down: Displace's
    // `mapDocument` there names an open document too.
    if command == SMART_FILTER_SET_PARAMS
        && let Some(v) = o.get_mut("params").and_then(Value::as_object_mut).and_then(|f| f.get_mut("mapDocument"))
    {
        remap(v);
    }
    // Adding a document makes it active: the command still runs on the edited one.
    s.set_active(0);
}

/// The same document parameters the preview imports also identify its pixel dependencies.
/// Keep their revisions separate from command params and slider changes.
pub(crate) fn preview_source_revisions(session: &photocraft_engine::Session, command: &str, params: &Value) -> Vec<(photocraft_doc::DocId, u64)> {
    let Some(spec) = photocraft_engine::commands::find(command) else { return Vec::new() };
    let mut indices: Vec<_> = document_keys(spec.params).into_iter().filter_map(|key| params.get(&key)?.as_u64()).collect();
    if command == crate::dialogs::calculations_ui::COMMAND {
        indices.extend(["source1", "source2"].into_iter().filter_map(|key| params.get(key)?.get("document")?.as_u64()));
    }
    // Smart-filter Displace has its map document one level down, as in add_source_documents.
    if command == SMART_FILTER_SET_PARAMS
        && let Some(index) = params.get("params").and_then(|p| p.get("mapDocument")).and_then(Value::as_u64)
    {
        indices.push(index);
    }
    indices
        .into_iter()
        .filter_map(|index| {
            let st = session.documents().get(usize::try_from(index).ok()?)?;
            Some((st.doc.id, st.revision))
        })
        .collect()
}

/// Cached preview state on the app.
pub struct FilterPreview {
    pub key: FilterPreviewKey,
    pub result: Option<Arc<Document>>,
    /// The canvas composite, handed to the dialog pane once on its next paint.
    pub(crate) pane_composite: Option<photocraft_compose::Buffer>,
    /// The first frame has full pixel detail and uses an approximate low-frequency component.
    pub fast: bool,
    /// OK was pressed and the filter runs as a background job: the preview stays on screen until
    /// the job lands, so the canvas doesn't flash the unfiltered image in between.
    pub committing: bool,
}

/// Identity of one filter dialog's live preview: the request the preview worker computes.
///
/// `PartialEq` is the whole request: it says a worker result is exactly what the dialog is asking
/// for now. Whether a result belongs to the open preview at all is `LivePreview::owns`.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterPreviewKey {
    pub doc: photocraft_doc::DocId,
    pub revision: u64,
    pub sources: Vec<(photocraft_doc::DocId, u64)>,
    pub dialog: DialogId,
    /// Which open of the dialog this is (`DialogHost::open_serial`): a dialog's id repeats at every open of its command.
    pub open: u64,
    pub active: Option<photocraft_doc::LayerId>,
    pub target: photocraft_engine::channel_cmds::ChannelTarget,
    pub command: String,
    pub params: Value,
    pub k: u32,
    pub tool_colors: ([f32; 4], [f32; 4]),
    /// The scratch read-error generation (`crate::scratch_reads`): a tile that fails to read and recovers changes
    /// the pixels without a new revision, and a preview computed during the error must not be kept.
    pub scratch: u64,
}

#[cfg(test)]
#[path = "artboard_from_layers_fields_tests.rs"]
mod artboard_from_layers_fields_tests;
#[cfg(test)]
mod artboard_from_layers_size_range_tests;
#[cfg(test)]
#[path = "color_halftone_angle_range_tests.rs"]
mod color_halftone_angle_range_tests;
#[cfg(test)]
#[path = "color_halftone_labels_tests.rs"]
mod color_halftone_labels_tests;
#[cfg(test)]
#[path = "contract_selection_labels_tests.rs"]
mod contract_selection_labels_tests;
#[cfg(test)]
#[path = "convert_profile_options_tests.rs"]
mod convert_profile_options_tests;
#[cfg(test)]
#[path = "custom_filter_remember_tests.rs"]
mod custom_filter_remember_tests;
#[cfg(test)]
#[path = "define_brush_name_length_tests.rs"]
mod define_brush_name_length_tests;
#[cfg(test)]
mod emboss_angle_range_tests;
#[cfg(test)]
#[path = "expand_selection_labels_tests.rs"]
mod expand_selection_labels_tests;
#[cfg(test)]
#[path = "fade_layout_tests.rs"]
mod fade_layout_tests;
#[cfg(test)]
#[path = "feather_selection_labels_tests.rs"]
mod feather_selection_labels_tests;
#[cfg(test)]
#[path = "flame_selected_path_tests.rs"]
mod flame_selected_path_tests;
#[cfg(test)]
mod global_light_angle_range_tests;
#[cfg(test)]
mod global_light_preview_tests;
#[cfg(test)]
mod hdr_toning_methods_tests;
#[cfg(test)]
mod hdr_toning_range_tests;
#[cfg(test)]
mod oil_paint_angle_range_tests;
#[cfg(test)]
mod replace_color_field_input_tests;
#[cfg(test)]
#[path = "smooth_selection_labels_tests.rs"]
mod smooth_selection_labels_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "trim_alt_reset_tests.rs"]
mod trim_alt_reset_tests;
#[cfg(test)]
#[path = "trim_background_tests.rs"]
mod trim_background_tests;
#[path = "trim_dialog.rs"]
pub(crate) mod trim_dialog;
#[cfg(test)]
#[path = "trim_dialog_layout_tests.rs"]
mod trim_dialog_layout_tests;

#[cfg(test)]
#[path = "duotone_reopen_tests.rs"]
mod duotone_reopen_tests;

#[cfg(test)]
mod hdr_toning_reopen_tests;

#[cfg(test)]
#[path = "defringe_width_tooltip_tests.rs"]
mod defringe_width_tooltip_tests;

#[cfg(test)]
#[path = "defringe_width_memory_tests.rs"]
mod defringe_width_memory_tests;
#[cfg(test)]
#[path = "defringe_width_range_tests.rs"]
mod defringe_width_range_tests;

#[cfg(test)]
mod shadows_highlights_reopen_tests;

#[cfg(test)]
#[path = "shadows_highlights_defaults_tests.rs"]
mod shadows_highlights_defaults_tests;

#[cfg(test)]
mod shadows_highlights_shh_buttons_tests;

#[cfg(test)]
mod shadows_highlights_clip_fields_tests;

#[cfg(test)]
mod multi_channel_dialog_tests {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    use super::*;

    /// The command parameters of the open dialog `id`.
    fn dialog_params(app: &PhotocraftApp, id: DialogId, command: &str) -> Value {
        command_params(command, app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the hosted dialog").fields())
    }

    #[test]
    fn filter_mask_dialog_keeps_its_target_when_color_channels_change() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width":32,"height":24,"mode":"lab","depth":16})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("filter.blur.gaussianBlur", json!({"radius":2})).unwrap();
        app.run("paint.stroke", json!({"points":[[8,0],[8,23]],"size":8,"hardness":1,"color":"#000000","target":"filterMask"})).unwrap();
        app.run("channel.target", json!({"colors":[0,2]})).unwrap();
        app.run("view.layerMask", json!({"mode":"gray","mask":"filter"})).unwrap();
        let command = "filter.blur.gaussianBlur";
        let id = open(&mut app, command).unwrap();
        let params = dialog_params(&app, id, command);
        assert_eq!(params["target"], "filterMask");
        app.run("channel.target", json!({"channel":"composite"})).unwrap();
        let st = app.session.active().unwrap();
        let layer = st.active_layer.unwrap();
        let preview = preview_document(&st.doc, Some(layer), command, &params, 1).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let mask = |doc: &Document| match &doc.layer(layer).unwrap().content {
            photocraft_doc::LayerContent::Smart(sm) => sm.filter_mask.clone(),
            _ => panic!("expected a smart object"),
        };
        assert_eq!(mask(&app.session.active().unwrap().doc), mask(&preview));
    }

    #[test]
    fn mask_view_dialogs_capture_the_mask_for_preview_and_confirmation() {
        for (command, mode, depth) in
            [("image.adjustments.levels", "lab", 16), ("image.adjustments.curves", "rgb", 8), ("filter.blur.gaussianBlur", "cmyk", 32)]
        {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            let ctx = app.ctx().clone();
            app.run("file.new", json!({"width":32,"height":24,"mode":mode,"depth":depth})).unwrap();
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.session
                .edit("Mask edge", |doc, id| {
                    doc.layer_mut(id.unwrap()).unwrap().mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 24), &[0.25]);
                    Ok(())
                })
                .unwrap();
            app.run("channel.target", json!({"colors":[0,2]})).unwrap();
            app.run("view.layerMask", json!({"mode":"gray"})).unwrap();
            let adjust = command.starts_with("image.");
            let id = if adjust { crate::adjust_dialog::open(&mut app, command).unwrap() } else { open(&mut app, command).unwrap() };
            let (key, value) = match command {
                "image.adjustments.levels" => ("gamma", json!(1.4)),
                "image.adjustments.curves" => ("points", json!([[0, 0], [100, 160], [255, 255]])),
                _ => ("radius", json!(2)),
            };
            if adjust {
                // The adjustment dialog's fields are its typed value; an engine parameter is laid over its command parameters.
                let mut shown = crate::adjust_dialog::command_params(&app, id);
                shown[key] = value;
                assert!(crate::adjust_dialog::apply_params(&mut app, id, &shown), "the dialog takes {key}");
            } else {
                app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
            }
            let params = if adjust { crate::adjust_dialog::command_params(&app, id) } else { dialog_params(&app, id, command) };
            assert_eq!(params["target"], json!("mask"));
            app.run("channel.target", json!({"channel":{"color":1}})).unwrap();
            let st = app.session.active().unwrap();
            let layer = st.active_layer.unwrap();
            let before = st.doc.layer(layer).unwrap().clone();
            let preview = preview_document(&st.doc, Some(layer), command, &params, 1).unwrap();
            let shown = preview.layer(layer).unwrap();
            assert_eq!(shown.surface(), before.surface());
            assert_ne!(shown.mask.as_ref().unwrap().surface, before.mask.as_ref().unwrap().surface);
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            let actual = app.session.active().unwrap().doc.layer(layer).unwrap();
            assert_eq!(actual.surface(), before.surface());
            assert_eq!(actual.mask.as_ref().unwrap().surface, shown.mask.as_ref().unwrap().surface);
        }
    }

    #[test]
    fn ordinary_filter_captures_the_set_and_preview_equals_confirmation() {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width":32,"height":24,"depth":16})).unwrap();
        session
            .edit("edge", |doc, id| {
                doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 16, 24), &[0.2, 0.4, 0.6, 1.0]);
                Ok(())
            })
            .unwrap();
        session.execute("channel.target", json!({"colors":[0,2]})).unwrap();
        let mut app = PhotocraftApp::new(session, Default::default());
        let command = "filter.blur.gaussianBlur";
        let id = open(&mut app, command).unwrap();
        let params = dialog_params(&app, id, command);
        assert_eq!(params["target"], json!({"colors":[0,2]}));
        app.session.execute("channel.target", json!({"channel":"green"})).unwrap();
        let st = app.session.active().unwrap();
        let layer = st.active_layer.unwrap();
        let preview = preview_document(&st.doc, Some(layer), command, &params, 1).unwrap();
        app.session.execute(command, params).unwrap();
        assert_eq!(preview.layer(layer).unwrap().surface(), app.session.active().unwrap().doc.layer(layer).unwrap().surface());
    }
}

#[cfg(test)]
#[path = "assign_profile_cancel_memory_tests.rs"]
mod assign_profile_cancel_memory_tests;

#[cfg(test)]
#[path = "assign_profile_32bit_tests.rs"]
mod assign_profile_32bit_tests;
#[cfg(test)]
#[path = "expand_selection_slider_tests.rs"]
mod expand_selection_slider_tests;

#[cfg(test)]
#[path = "../define_custom_shape_thumbnail_tests.rs"]
mod define_custom_shape_thumbnail_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../define_custom_shape_dialog_tests.rs"]
mod define_custom_shape_dialog_tests;

#[cfg(test)]
#[path = "../define_custom_shape_path_tests.rs"]
mod define_custom_shape_path_tests;

#[cfg(test)]
#[path = "../define_brush_empty_area_before_name_tests.rs"]
mod define_brush_empty_area_before_name_tests;
#[cfg(test)]
#[path = "warp_text_empty_field_tests.rs"]
mod warp_text_empty_field_tests;
#[cfg(test)]
#[path = "filter_dialog/warp_text_styles_tests.rs"]
mod warp_text_styles_tests;

#[cfg(test)]
#[path = "warp_text_none_controls_tests.rs"]
mod warp_text_none_controls_tests;

#[cfg(test)]
#[path = "warp_text_none_reset_tests.rs"]
mod warp_text_none_reset_tests;

#[cfg(test)]
#[path = "color_settings_preview_tests.rs"]
mod color_settings_preview_tests;
#[cfg(test)]
#[path = "feather_selection_decimals_tests.rs"]
mod feather_selection_decimals_tests;

#[cfg(test)]
#[path = "match_color_use_selection_state_tests.rs"]
mod match_color_use_selection_state_tests;

#[cfg(test)]
#[path = "trace_contour_edge_tests.rs"]
mod trace_contour_edge_tests;

#[cfg(test)]
#[test]
fn batch_folder_completion_distinguishes_clean_no_output_from_logged_failures() {
    use serde_json::json;
    assert!(batch_output_completed(&json!({"files": [], "errors": []})), "a Batch action can succeed without a save");
    assert!(!batch_output_completed(&json!({"files": [], "errors": [{"message": "failed"}]})));
}

#[cfg(test)]
#[test]
fn a_saved_copy_of_a_listed_builtin_selects_that_builtin() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("my copy.icc");
    let path = file.to_str().unwrap();
    let mut bytes = craft::cms::Builtin::DotGain20Compat.profile().to_bytes().to_vec();
    std::fs::write(&file, &bytes).unwrap();
    let found = builtin_copy("edit.colorSettings", path).unwrap();
    assert_eq!(found["path"], "dot-gain-20-compat");
    assert_eq!(found["colorSpace"], "gray");
    assert_eq!(builtin_copy("view.proofSetup", path), None);

    // The same description and size but another creation date is a different profile.
    bytes[24] ^= 1;
    std::fs::write(&file, &bytes).unwrap();
    assert_eq!(builtin_copy("edit.colorSettings", path), None);
}

#[cfg(test)]
#[test]
fn flame_dialog_shows_arrangement_instead_of_seed_while_tree_and_frame_keep_seed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let flame_spec = photocraft_engine::commands::find("filter.render.flame").unwrap();
    let flame_rows = params(&mut app, "filter.render.flame", flame_spec.params);
    assert!(!flame_rows.iter().any(|p| p.key == "seed"), "Flame dialog hides seed");
    let rand_idx = flame_rows.iter().position(|p| p.key == "randomizeShapes").expect("randomizeShapes row");
    let arr_idx = flame_rows.iter().position(|p| p.key == "arrangement").expect("arrangement row");
    assert_eq!(arr_idx, rand_idx + 1, "Arrangement is the last of the detail fields");
    let ParamKind::Range { min, max, default, .. } = flame_rows[arr_idx].kind else {
        panic!("Arrangement should be a range slider");
    };
    assert_eq!((min, max, default), (1.0, 100.0, 1.0));

    for cmd in ["filter.render.tree", "filter.render.pictureFrame"] {
        let spec = photocraft_engine::commands::find(cmd).unwrap();
        let rows = params(&mut app, cmd, spec.params);
        let seed = rows.iter().find(|p| p.key == "seed").unwrap_or_else(|| panic!("{cmd} keeps seed"));
        assert!(matches!(seed.kind, ParamKind::Int { .. }), "{cmd} seed stays an Int row");
    }
}

#[cfg(test)]
#[test]
fn smart_sharpen_radius_keeps_a_nonlinear_scale_at_zero_min() {
    let spec = photocraft_engine::commands::find("filter.sharpen.smartSharpen").expect("command registered").params;
    let layer = format!("{}sharpen.smartSharpen", photocraft_engine::filter_layer::NEW_PREFIX);
    for command in ["filter.sharpen.smartSharpen", layer.as_str()] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let rows = params(&mut app, command, spec);
        let range_of = |key: &str| {
            rows.iter().find_map(|p| match p.kind {
                ParamKind::Range { min, max, scale, .. } if p.key == key => Some((min, max, scale)),
                _ => None,
            })
        };
        let (amount_min, amount_max, _) = range_of("amount").expect("amount row");
        assert_eq!((amount_min, amount_max), (0.0, 500.0), "{command}: amount");
        let (min, max, scale) = range_of("radius").expect("radius row");
        assert_eq!((min, max), (0.0, 64.0), "{command}: radius");
        let range = min..=max;
        assert!(scale.position(&range, 0.0).abs() < 1e-6, "{command}: left end");
        assert!((scale.position(&range, 64.0) - 1.0).abs() < 1e-6, "{command}: right end");
        assert!(scale.position(&range, 1.0) > SliderScale::Linear.position(&range, 1.0) + 0.1, "{command}: small radii keep room on the track");
        assert!(scale.value_at(&range, 0.5) < 16.0, "{command}: midpoint stays in the low-radius range");
    }
}
