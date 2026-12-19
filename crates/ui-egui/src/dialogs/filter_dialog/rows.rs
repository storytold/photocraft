//! The filter dialogs' rows that need the app: what the schema parser cannot build from a spec string.
//!
//! [`custom_rows`] turns the parsed rows of one command into the rows the dialog shows: Indexed Color's matte and
//! colour count, Lens Blur's depth sources, the installed profiles, Color Lookup's LUT picker, Match Color's
//! source document and layer, Replace Color's droppers and Result, Radial Blur's centre and the Blur Gallery's
//! blur row.
//!
//! These rows keep values under keys no command parameter has (`matteColor`, `sampleTool`, `resultPicked`,
//! `lutSize`, `lutError`, `lutCube`, `lutPicked`) and Lens Blur's `channel:N` sources and Match Color's textual
//! `source`; the family's `command_params` (dialogs-w24) maps them back and leaves the private ones out.

use std::path::PathBuf;
use std::sync::Arc;

use craft::behavior::{CursorBadge, EditEvent, IconId, Mixed};
use craft::cms::lutfile::write_cube;
use craft::cms::{Builtin, ColorSpace};
use craft::color_ui::ui::{LutChoice, LutPicker, LutPickerOutput};
use craft::imaging::ui::color_range::{ColorSamples, SampleSign, SampleTool};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::buttons::ToggleButton;
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::requests::EyedropperRequest;
use craft::ui::style::TypeRole;
use craft::ui::text::NumberField;
use photocraft_engine::installed_profiles::InstalledProfile;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const INDEXED_COLOR: &str = "image.mode.indexedColor";
pub(crate) const LENS_BLUR: &str = "filter.blur.lensBlur";
const MATCH_COLOR: &str = "image.adjustments.matchColor";
const COLOR_LOOKUP: &str = "image.adjustments.colorLookup";
pub(crate) const REPLACE_COLOR: &str = "image.adjustments.replaceColor";
pub(crate) const RADIAL_BLUR: &str = "filter.blur.radialBlur";
const HDR_TONING: &str = "image.adjustments.hdrToning";
/// The note HDR Toning shows in place of options for Highlight Compression and Equalize Histogram (#14725).
const HDR_NO_OPTIONS: &str = "__hdrNoOptions";

/// Where Indexed Color's custom matte colour is kept; `matte` is `custom` while it applies.
pub(crate) const MATTE_COLOR: &str = "matteColor";
/// The Replace Color dropper armed: `sample`, `add`, `subtract`, or empty when none is.
pub(crate) const SAMPLE_TOOL: &str = "sampleTool";
/// The colour the Result swatch's Color Picker answers into; it is there only from the answer to the next pass.
const RESULT_PICKED: &str = "resultPicked";
/// The size and name of the LUT Load 3D LUT… embedded, and why one could not be read.
const LUT_SIZE: &str = "lutSize";
const LUT_ERROR: &str = "lutError";
/// Whether the chosen LUT is a `.cube` table: Data Order and Table Order show only then (#14423).
const LUT_CUBE: &str = "lutCube";
/// A LUT Load 3D LUT… read. The picker hands over the parsed table, not the file's format, so the row can't tell a
/// `.cube` from a `.3dl` or `.look`: such a LUT takes no Data Order or Table Order, as before #14423.
const LUT_PICKED: &str = "lutPicked";

/// Builds the rows `command`'s dialog shows from the rows `params` the spec parser made.
pub(crate) fn custom_rows(app: &mut PhotocraftApp, command: &str, params: &mut Vec<Param>) {
    match command {
        INDEXED_COLOR => indexed_color(app, params),
        LENS_BLUR => lens_blur(app, params),
        MATCH_COLOR => match_color(app, params),
        COLOR_LOOKUP => color_lookup(app, params),
        REPLACE_COLOR => replace_color(app, params),
        RADIAL_BLUR => radial_blur(params),
        "edit.colorSettings" => color_settings_gray_spot(params),
        HDR_TONING => hdr_toning(params),
        _ if crate::blur_pins::handles(command) => {
            if let Some((kind, bounds, start)) = crate::blur_pins::initial(app, command) {
                let canvas = crate::blur_pins::canvas_bounds(app).unwrap_or(bounds);
                params.push(crate::blur_pins::blur_row(kind, bounds, canvas, crate::blur_pins::smart_layer_active(app), start));
            }
        }
        _ => {}
    }
    // Which space a Blur Gallery filter's pins are in (Path Blur's included) is the dialog's own business, not a row
    // the user sets.
    if photocraft_engine::smart_cmds::is_blur_gallery(command) {
        params.retain(|p| p.key != photocraft_engine::smart_cmds::PIN_SPACE);
    }
}

/// The row `key` of `params`, mutably.
fn row<'a>(params: &'a mut [Param], key: &str) -> Option<&'a mut Param> {
    params.iter_mut().find(|p| p.key == key)
}

/// Replaces the kind of the row `key`, passing the old one.
fn retype(params: &mut [Param], key: &str, kind: impl FnOnce(&ParamKind) -> ParamKind) {
    if let Some(p) = row(params, key) {
        p.kind = kind(&p.kind);
    }
}

// --- Indexed Color ---------------------------------------------------------------------------------------------

/// The matte menu's entries: the named mattes, then `custom` for the colour row after it.
fn matte_options() -> Vec<(String, Label)> {
    [
        ("none", Label::from(tl!("None"))),
        ("foreground", Label::from(tl!("Foreground Color"))),
        ("background", Label::from(tl!("Background Color"))),
        ("white", Label::from(tl!("White"))),
        ("black", Label::from(tl!("Black"))),
        ("gray", Label::from(tl!("50% Gray"))),
        ("netscapeGray", Label::from(tl!("Netscape Gray"))),
        ("custom", Label::from(tl!("Other…"))),
    ]
    .into_iter()
    .map(|(id, label)| (id.to_owned(), label))
    .collect()
}

fn indexed_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    retype(params, "colors", |old| {
        let default = match old {
            ParamKind::Range { default, .. } => default.round().clamp(2.0, 256.0) as i64,
            _ => 256,
        };
        ParamKind::int(Some(2), Some(256), default)
    });
    let Some(at) = params.iter().position(|p| p.key == "matte") else { return };
    retype(params, "matte", |old| {
        let default = match old {
            ParamKind::Choice { default, .. } => default.clone(),
            _ => None,
        };
        ParamKind::choice(matte_options(), default)
    });
    // The picker opens on the document-encoded foreground, as the named matte it replaces would.
    let seed = indexed_matte_seed(&indexed_matte_defaults(app), "foreground").unwrap_or([1.0; 3]);
    let matte_color = Param::new(MATTE_COLOR, Label::from(tl!("Matte Color")), ParamKind::color(Some(seed))).visible_when("matte", "custom");
    params.insert(at + 1, matte_color);
}

/// The tool colours as the active document encodes them; `None` where the document cannot hold the colour.
pub(crate) struct MatteColors {
    foreground: Option<[f32; 3]>,
    background: Option<[f32; 3]>,
}

/// The foreground and background in the active document's encoding.
pub(crate) fn indexed_matte_defaults(app: &PhotocraftApp) -> MatteColors {
    let Some(doc) = app.session.active().map(|state| state.doc.as_ref()) else { return MatteColors { foreground: None, background: None } };
    let convert = |color| photocraft_engine::mode_cmds::indexed_matte_from_working_rgb(&app.session, doc, color).ok();
    MatteColors { foreground: convert(app.session.tools.foreground), background: convert(app.session.tools.background) }
}

/// The colour a matte choice or `#rrggbb` stands for, in the document's encoding.
pub(crate) fn indexed_matte_seed(colors: &MatteColors, value: &str) -> Option<[f32; 3]> {
    match value {
        "foreground" => colors.foreground,
        "background" => colors.background,
        "black" => Some([0.0; 3]),
        "gray" => Some([128.0 / 255.0; 3]),
        "netscapeGray" => Some([192.0 / 255.0; 3]),
        "none" | "white" => Some([1.0; 3]),
        _ => Srgba::from_hex(value).map(Srgba::to_rgb_array),
    }
}

// --- Lens Blur -------------------------------------------------------------------------------------------------

/// The active document's channel names, in index order.
fn channel_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().map(|d| d.doc.channels.iter().map(|c| c.name.clone()).collect()).unwrap_or_default()
}

/// Lens Blur's Source menu entry for the alpha channel at `index`. By index, not name: two
/// channels may share a name, and each must be choosable.
pub(crate) fn channel_choice(index: usize) -> String {
    format!("channel:{index}")
}

/// The channel index a Source menu entry names.
pub(crate) fn channel_of_choice(id: &str) -> Option<usize> {
    id.strip_prefix("channel:")?.parse().ok()
}

/// The alpha channel `v` names (an index, or a name: the first channel so named), as the
/// engine reads `depthChannel`.
pub(crate) fn channel_index(v: &Value, names: &[String]) -> Option<usize> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < names.len()),
        Value::String(name) => names.iter().position(|n| n == name),
        _ => None,
    }
}

/// Lens Blur's Depth Map Source lists the document's alpha channels after None, Transparency
/// and Layer Mask, as in Photoshop (#7400).
fn lens_blur(app: &PhotocraftApp, params: &mut [Param]) {
    let names = channel_names(app);
    if let Some(depth_map) = row(params, "depthMap") {
        if let ParamKind::Choice { options, default, .. } = &mut depth_map.kind {
            options.retain(|(id, _)| id != "channel");
            options.extend(names.iter().enumerate().map(|(i, name)| (channel_choice(i), Label::from(name.clone()))));
            // A source that names a channel of one document is never carried to another, so the menu opens as None.
            *default = Some("none".into());
        }
        *depth_map = depth_map.clone().not_remembered();
    }
}

/// Opens Lens Blur's values on the menu's own ids: a `channel` source with its `depthChannel` (an index or a
/// name) becomes `channel:N`; one without a channel this document has (references aren't remembered) is None.
pub(crate) fn lens_blur_channels(app: &PhotocraftApp, fields: &mut DialogFields) {
    let names = channel_names(app);
    let depth = fields.remove("depthChannel").and_then(|v| serde_json::to_value(v).ok());
    let source = fields.text("depthMap").map(str::to_owned);
    let known = source.as_deref().and_then(channel_of_choice).filter(|i| *i < names.len());
    let chosen = match source.as_deref() {
        Some("channel") => depth.as_ref().and_then(|v| channel_index(v, &names)),
        _ => known,
    };
    if let Some(i) = chosen {
        fields.set("depthMap", channel_choice(i));
    } else if source.as_deref().is_some_and(|s| s == "channel" || channel_of_choice(s).is_some()) {
        fields.set("depthMap", "none");
    }
}

// --- Color Settings: Gray and Spot -----------------------------------------------------------------------------

/// Only these two working-space controls change; retain the installed profiles already appended by params().
fn color_settings_gray_spot(params: &mut [Param]) {
    if let Some(gray) = row(params, "workingGray")
        && let ParamKind::Choice { options, .. } = &mut gray.kind
    {
        let installed: Vec<_> = options.iter().filter(|(id, _)| is_installed_id(id)).cloned().collect();
        *options = Builtin::GRAY_WORKING_SPACES.into_iter().map(|b| (b.id().to_owned(), Label::from(b.description()))).chain(installed).collect();
    }
    if let Some(spot) = row(params, "spotDotGain") {
        *spot = spot_dot_gain_row(spot.label.clone());
    }
}

const SPOT_GAINS: [f64; 5] = [10.0, 15.0, 20.0, 25.0, 30.0];
const SPOT_GAIN: &str = "spotDotGain";
/// The value at which the user chose to edit a preset numerically in this dialog.
const SPOT_CUSTOM_EDIT: &str = "__spotCustomEdit";

/// Keep one numeric setting, with presets and an inline field for a custom value.
fn spot_dot_gain_row(label: Label) -> Param {
    let name = label.clone();
    Param::custom(SPOT_GAIN, label, move |ui, fields, _| {
        let gain = fields.number(SPOT_GAIN).filter(|g| g.is_finite() && (0.0..=49.0).contains(g)).unwrap_or(20.0);
        let custom = !SPOT_GAINS.contains(&gain) || fields.number(SPOT_CUSTOM_EDIT) == Some(gain);
        let env = Env::of(ui);
        let units = env.units();
        let custom_name = if custom {
            let text = units.text(UnitKind::Percent, gain, 0..=12);
            Label::from(crate::i18n::fmt(tl!("Custom ({value})"), &[("value", &text)]))
        } else {
            Label::from(tl!("Custom"))
        };
        let mut entries = vec![Entry::new(None, custom_name)];
        entries.extend(
            SPOT_GAINS.into_iter().map(|g| Entry::new(Some(g), Label::from(crate::i18n::fmt(tl!("Dot Gain {value}"), &[("value", &units.percent(g))])))),
        );
        ui.vertical(|ui| {
            let out = Select::new(name.clone(), Bind::given((!custom).then_some(gain)), &entries).show(ui);
            let edit_custom = match out.value().copied() {
                Some(Some(preset)) => {
                    fields.set(SPOT_GAIN, preset);
                    fields.remove(SPOT_CUSTOM_EDIT);
                    false
                }
                Some(None) => {
                    fields.set(SPOT_CUSTOM_EDIT, gain);
                    true
                }
                None => custom,
            };
            if !edit_custom {
                return out.response().clone();
            }
            let number = NumberField::new(tl!("Spot Dot Gain"), Bind::given(Some(gain)))
                .range(0.0..=49.0)
                .unit_kind(UnitKind::Percent)
                .max_decimals(12)
                .select_on_focus()
                .show(ui);
            if let Some(alert) = number.out_of_range {
                super::color_settings_presets::queue_range_alert(ui, alert);
            }
            if let Some(value) = number.edit.value().copied().flatten().filter(|g| (0.0..=49.0).contains(g)) {
                fields.set(SPOT_GAIN, value);
                fields.set(SPOT_CUSTOM_EDIT, value);
            }
            out.response().clone().union(number.edit.response)
        })
        .inner
    })
    .opens_with(20.0)
    .on_set(set_spot_dot_gain)
}

fn set_spot_dot_gain(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let gain = value.as_f64().filter(|g| g.is_finite() && (0.0..=49.0).contains(g)).ok_or_else(|| "spotDotGain must be a number in 0..49".to_string())?;
    fields.set(key, gain);
    fields.remove(SPOT_CUSTOM_EDIT);
    Ok(())
}

// --- Installed profiles ----------------------------------------------------------------------------------------

/// Schema dialogs whose `profile` menu lists the installed profiles after the built-ins.
const PROFILE_DIALOGS: &[&str] = &["edit.assignProfile", "edit.convertToProfile", "view.proofSetup"];

/// Which installed profiles a menu of `cmd` lists after its built-ins, if it lists any: every
/// destination profile for the `profile` menus of [`PROFILE_DIALOGS`], and for Color Settings'
/// working spaces those of that space, as Photoshop lists them (#6323). An RGB working space or
/// the monitor profile is a display or colour-space profile, not a scanner's or a printer's.
fn installed_filter(cmd: &str, key: &str) -> Option<fn(&InstalledProfile) -> bool> {
    use craft::cms::ProfileClass;
    match (cmd, key) {
        (c, "profile") if PROFILE_DIALOGS.contains(&c) => Some(|_| true),
        ("edit.colorSettings", "workingRgb" | "monitorProfile") => {
            Some(|i| i.color_space == ColorSpace::Rgb && matches!(i.class, ProfileClass::Display | ProfileClass::ColorSpace))
        }
        ("edit.colorSettings", "workingCmyk") => Some(|i| i.color_space == ColorSpace::Cmyk),
        ("edit.colorSettings", "workingGray") => Some(|i| i.color_space == ColorSpace::Gray),
        _ => None,
    }
}

/// The `installed` profiles a menu of `cmd` lists (see [`installed_filter`]), by path and description.
pub(crate) fn installed_choices(cmd: &str, key: &str, installed: &[InstalledProfile]) -> Vec<(String, String)> {
    let Some(fits) = installed_filter(cmd, key) else { return Vec::new() };
    installed.iter().filter(|i| i.is_destination() && fits(i)).map(|i| (i.path.clone(), i.description.clone())).collect()
}

/// A choice id that names an installed file rather than a built-in profile id.
fn is_installed_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.ends_with(".icc") || lower.ends_with(".icm") || id.contains('/') || id.contains('\\')
}

/// Rebuilds the installed-profile entries of `params` (listed at open). Safe to call again: the
/// previous paths are dropped first, so a profile imported while the dialog is open appears on the next frame.
pub(super) fn refresh_installed(command: &str, params: &mut [Param]) {
    if !params.iter().any(|p| installed_filter(command, &p.key).is_some()) {
        return;
    }
    let installed = photocraft_engine::installed_profiles::installed();
    for p in params.iter_mut() {
        let choices = installed_choices(command, &p.key, &installed);
        if let ParamKind::Choice { options, .. } = &mut p.kind {
            options.retain(|(id, _)| !is_installed_id(id));
            options.extend(choices.into_iter().map(|(path, description)| (path, Label::from(description))));
        }
    }
}

// --- Color Lookup ----------------------------------------------------------------------------------------------

/// The picker's choice for the values the row holds: a LUT loaded from a file, a folder file, or a built-in look.
fn lut_choice(fields: &DialogFields) -> LutChoice {
    if let Some(name) = fields.text("fileName").filter(|_| fields.text("data").is_some_and(|d| !d.is_empty())) {
        let size = fields.int(LUT_SIZE).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        return LutChoice::loaded(name.strip_suffix(".cube").unwrap_or(name), size);
    }
    if let Some(file) = fields.text("file").filter(|f| !f.is_empty()) {
        return LutChoice::Folder(PathBuf::from(file));
    }
    let look = fields.text("lut").unwrap_or("none");
    photocraft_engine::adjust_cmds::LOOKS.iter().find(|(known, _)| *known == look).map_or(LutChoice::None, |(known, _)| LutChoice::Builtin(known))
}

/// Whether the chosen LUT is a `.cube` file, which Data Order and Table Order apply to: a LUT folder file or given
/// text that the command reads as Cube. An explicit LUT Format decides that, as it does for the command; under Auto
/// the file name does, and given text with no file name is read as `lut.cube`, as the command reads it. Built-in
/// looks are no files and have no orders, and a LUT Load 3D LUT… read has no known format ([`LUT_PICKED`]).
pub(crate) fn lut_is_cube(fields: &DialogFields) -> bool {
    let named_cube = |name: &str, bytes: &[u8]| match fields.text("lutFormat") {
        Some("cube") => true,
        Some("3dl" | "look") => false,
        _ => {
            matches!(craft::cms::lutfile::Format::detect(name, bytes), craft::cms::lutfile::Format::Cube)
                && std::path::Path::new(name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cube"))
        }
    };
    // Given text, which the command reads before a built-in look, under its file name or, with none, as `lut.cube`;
    // under Auto the command still tells a `.look` by its text.
    let given = || {
        let data = fields.text("data").filter(|data| !data.is_empty())?;
        let name = fields.text("fileName").filter(|name| !name.is_empty()).unwrap_or("lut.cube");
        Some(named_cube(name, data.as_bytes()))
    };
    match lut_choice(fields) {
        LutChoice::Folder(path) => named_cube(&path.to_string_lossy(), b""),
        _ => fields.bool(LUT_PICKED) != Some(true) && given().unwrap_or(false),
    }
}

/// Keeps [`LUT_CUBE`] in step with the chosen LUT; written only when it changes.
fn sync_lut_cube(fields: &mut DialogFields) {
    let cube = lut_is_cube(fields);
    if fields.bool(LUT_CUBE) != Some(cube) {
        fields.set(LUT_CUBE, cube);
    }
}

/// Data Order and Table Order (#14423): a pair of radio buttons each, shown only while a `.cube` is the LUT, as
/// the reference application does. Not remembered, so every opening starts at its defaults (RGB, BGR).
fn order_row(key: &str, label: Label, default: &str) -> Param {
    let options = vec![("rgb".to_owned(), Label::from(tl!("RGB"))), ("bgr".to_owned(), Label::from(tl!("BGR")))];
    Param::new(key, label, ParamKind::radio(options, Some(default.to_owned()))).visible_when(LUT_CUBE, true).not_remembered()
}

/// Writes a picked choice as the command's `lut` / `file` parameters; the loaded LUT already held is no pick.
///
/// A new pick also drops a recorded step's Data Encoding and Lut Format: they describe that step's data, and the
/// dialog does not show them (#14420).
fn set_lut_choice(fields: &mut DialogFields, choice: &LutChoice) {
    let clear = |fields: &mut DialogFields, keys: &[&str]| keys.iter().for_each(|key| drop(fields.remove(key)));
    fields.remove(LUT_ERROR);
    match choice {
        LutChoice::None => {
            fields.set("lut", "none");
            clear(fields, &["file", "data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        LutChoice::Builtin(id) => {
            fields.set("lut", *id);
            clear(fields, &["file", "data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        LutChoice::Folder(path) => {
            fields.set("lut", "none");
            fields.set("file", path.to_string_lossy().into_owned());
            clear(fields, &["data", "fileName", LUT_SIZE, LUT_PICKED, "dataEncoding", "lutFormat"]);
        }
        _ => {}
    }
}

/// Holds the LUT Load 3D LUT… read as the row's loaded LUT: its table as `.cube` text, which the command embeds,
/// marked [`LUT_PICKED`] because the file's own format is not known.
pub(crate) fn take_loaded_lut(fields: &mut DialogFields, lut: &craft::cms::lutfile::LutFile) {
    set_lut_choice(fields, &LutChoice::None);
    fields.set("data", write_cube(lut));
    fields.set("fileName", format!("{}.cube", lut.title));
    fields.set(LUT_SIZE, i64::try_from(lut.size).unwrap_or(0));
    fields.set(LUT_PICKED, true);
}

/// The values the command takes for the companion keys that were choice rows before they were hidden (#14420).
const LUT_COMPANION_CHOICES: [(&str, &[&str]); 3] =
    [("interpolation", &["trilinear", "tetrahedral"]), ("dataEncoding", &["text", "base64"]), ("lutFormat", &["auto", "cube", "3dl", "look"])];

/// The LUT row's set-time rule: the write the shared form makes for a companion (the value kept as given, `null`
/// clearing it), except that Interpolation, Data Encoding and Lut Format refuse a value outside the choices the
/// command takes, as the choice rows did before they were hidden, so the refusal comes when a script sets it.
fn set_lut_field(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if let Some((_, choices)) = LUT_COMPANION_CHOICES.iter().find(|(known, _)| *known == key)
        && !value.is_null()
        && !value.as_str().is_some_and(|text| choices.contains(&text))
    {
        return Err(format!("`{key}` can't take {value}"));
    }
    if value.is_null() {
        fields.remove(key);
    } else {
        fields.set(key, FieldValue::Json(value));
    }
    Ok(())
}

/// Color Lookup's 3D LUT menu lists the LUT folder's files after the built-in looks (#9754), as the adjustment
/// layer's Properties do: one picker row over the command's `lut`, `file` and, for a LUT loaded from a file,
/// `data` and `fileName`.
///
/// The picker is a `Param::custom` row and the spec's `lut` choice row is dropped, so none of those keys is ever
/// remembered: an OK with a built-in look or a LUT file leaves the next opening at "no LUT", as the reference
/// application does (#14422). Dither is remembered; hidden Interpolation always opens at its schema default so stale
/// remembered choices cannot silently change a fresh ordinary dialog. Explicit script and recorded-step values still
/// reach the command.
///
/// The dialog shows the 3D LUT File row, Dither and Preview, as the reference application's does (#14420):
/// Interpolation, Data, Data Encoding, File Name and Lut Format are rows that are never shown, so their values, a
/// recorded step's and a script's included, still reach the command. Interpolation is not remembered between ordinary
/// dialog openings. A script's value for Interpolation, Data Encoding or Lut Format
/// must be one of the choices the command takes, as it was when those rows were shown.
fn color_lookup(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let at = params.iter().position(|p| p.key == "lut").unwrap_or(params.len());
    params.retain(|p| !matches!(p.key.as_str(), "lut" | "file"));
    for p in params.iter_mut().filter(|p| matches!(p.key.as_str(), "interpolation" | "data" | "dataEncoding" | "fileName" | "lutFormat")) {
        p.shown = false;
        if p.key == "interpolation" {
            *p = p.clone().not_remembered();
        }
    }
    let folder = Some(app.session.prefs().file_handling.lut_folder.clone()).filter(|f| !f.is_empty()).map(PathBuf::from);
    // PLAN: `craft::cms` needs the umbrella's `cms` feature in crates/ui-egui/Cargo.toml (as `panels/adjust_ui.rs`).
    // The folder is read from the preferences here: `__lutFolder` cannot be a `DialogFields` key.
    let row = Param::custom("lut", Label::from(tl!("3D LUT File")), move |ui, fields, _| {
        let mut picker = LutPicker::new(Bind::given(lut_choice(fields))).load_prompt();
        if let Some(folder) = &folder {
            picker = picker.folder(folder.clone());
        }
        let out: LutPickerOutput = picker.show(ui);
        for event in &out.edit.events {
            if let EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = event {
                set_lut_choice(fields, after);
            }
        }
        match out.loaded {
            Some(Ok(lut)) => take_loaded_lut(fields, &lut),
            Some(Err(error)) => fields.set(LUT_ERROR, error.0),
            None => {}
        }
        sync_lut_cube(fields);
        if let Some(error) = fields.text(LUT_ERROR) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        out.edit.response
    })
    .companions(["file", "data", "fileName", "interpolation", "dataEncoding", "lutFormat"])
    .on_set(set_lut_field);
    params.insert(at.min(params.len()), row);
    for (key, label, default) in [("dataOrder", Label::from(tl!("Data Order")), "rgb"), ("tableOrder", Label::from(tl!("Table Order")), "bgr")] {
        if let Some(p) = params.iter_mut().find(|p| p.key == key) {
            *p = order_row(key, label, default);
        }
    }
}

// --- Match Color -----------------------------------------------------------------------------------------------

/// Match Color's source document and the source layer of it, from the documents open now. The layer row reads
/// the document `source` names, so it follows the menu.
fn match_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let documents = app.session.documents();
    if !params.iter().any(|p| p.key == "source") {
        let mut options = vec![("-1".to_owned(), Label::from(tl!("None")))];
        options.extend(documents.iter().enumerate().map(|(i, st)| (i.to_string(), Label::from(st.doc.name.clone()))));
        params.push(Param::new("source", Label::from(tl!("Source")), ParamKind::choice(options, Some("-1".into()))));
    }
    // A layer belongs to the document that was chosen: another source returns the layer to Merged.
    if let Some(source) = row(params, "source") {
        *source = source.clone().resets(["sourceLayer"]);
    }
    let layers: Arc<Vec<Vec<(i64, String)>>> = Arc::new(
        documents
            .iter()
            .map(|st| st.doc.walk().into_iter().rev().map(|(_, _, layer)| (i64::try_from(layer.id.0).unwrap_or(-1), layer.name.clone())).collect())
            .collect(),
    );
    let label = Label::from(tl!("Source Layer"));
    let name = label.clone();
    params.retain(|p| p.key != "sourceLayer");
    let count = documents.len();
    params.push(
        Param::custom("sourceLayer", label, move |ui, fields, _| {
            let source = fields.text("source").map(str::to_owned);
            let listed = source.as_deref().and_then(|s| s.parse::<usize>().ok()).and_then(|i| layers.get(i));
            let shown = layer_ref(fields).filter(|id| listed.is_some_and(|l| l.iter().any(|(known, _)| known == id))).unwrap_or(-1);
            let mut entries = vec![Entry::new(-1i64, Label::from(tl!("Merged")))];
            entries.extend(listed.into_iter().flatten().map(|(id, layer)| Entry::new(*id, Label::from(layer.clone()))));
            let out = Select::new(name.clone(), Bind::given(shown), &entries).enabled(listed.is_some()).show(ui);
            match out.value().copied() {
                Some(-1) => drop(fields.remove("sourceLayer")),
                Some(id) => fields.set("sourceLayer", id),
                None => {}
            }
            out.response().clone()
        })
        .enabled_when_in("source", (0..count).map(|i| i.to_string())),
    );
}

/// The source layer a form holds: the row's own choice, or the id a caller set through the row's key.
fn layer_ref(fields: &DialogFields) -> Option<i64> {
    fields.int("sourceLayer")
}

// --- Replace Color ---------------------------------------------------------------------------------------------

/// Replace Color (#4143): the "From" colour starts as the foreground and is sampled from the image with the
/// canvas droppers; the Result swatch shows the colour after the shift.
fn replace_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let fg = app.session.tools.foreground;
    retype(params, "color", |_| ParamKind::color(Some([fg[0], fg[1], fg[2]])));
    // Range only applies with Localized Color Clusters on, as in Photoshop.
    if let Some(range) = row(params, "range") {
        *range = range.clone().enabled_when("localized", true);
    }
    let at = params.iter().position(|p| p.key == "color").map_or(params.len(), |i| i + 1);
    params.insert(at, droppers_row());
    params.push(result_row());
}

/// The three droppers (#6280), as Photoshop's: Eyedropper, Add to Sample and Subtract from Sample. Clicking
/// the armed one puts it away. The dialog opens with the first armed (#6279), and Reset arms it again.
fn droppers_row() -> Param {
    Param::custom(SAMPLE_TOOL, Label::from(tl!("Eyedroppers")), |ui, fields, cx| {
        let armed = fields.text(SAMPLE_TOOL).unwrap_or_default().to_owned();
        // The body can run more than once in a pass and each run starts clean, so the request is filed on every run
        // while a dropper is armed: the host's arming is idempotent.
        if !armed.is_empty() {
            cx.arm_eyedropper(EyedropperRequest::new("color"));
        }
        let tools = [
            ("sample", Label::from(tl!("Pick Color From Image")), IconSpec::svg(IconId::new("eyedropper"))),
            ("add", Label::from(tl!("Add to Sample")), IconSpec::mark(CursorBadge::Add)),
            ("subtract", Label::from(tl!("Subtract from Sample")), IconSpec::mark(CursorBadge::Subtract)),
        ];
        let response = Row::new()
            .show(ui, |ui, _| {
                for (id, label, icon) in &tools {
                    let toggle = ToggleButton::new(label.clone(), Bind::given(armed == *id)).icon(icon.clone()).icon_only().id_salt(*id).show(ui);
                    match toggle.value().copied() {
                        Some(true) => {
                            fields.set(SAMPLE_TOOL, *id);
                        }
                        Some(false) => fields.set(SAMPLE_TOOL, ""),
                        None => {}
                    }
                }
            })
            .output;
        cx.sampling(!fields.text(SAMPLE_TOOL).unwrap_or_default().is_empty());
        response
    })
    .opens_with("sample")
}

/// The sampled colour after the Hue, Saturation and Lightness shift.
fn result_color(fields: &DialogFields) -> [f32; 3] {
    use photocraft_algo::tone;
    let from = fields.color("color").unwrap_or([0.0; 3]);
    let number = |key: &str| fields.number(key).unwrap_or(0.0) as f32;
    tone::replace_color_result(from, number("hue"), number("saturation"), number("lightness")).map(|v| v.clamp(0.0, 1.0))
}

/// Picking a Result in the Color Picker sets Hue, Saturation and Lightness so the sampled colour becomes it (#6278).
/// The picker's answer is the only write of `resultPicked`, and the pass that reads it removes it.
fn apply_picked_result(fields: &mut DialogFields) {
    use photocraft_algo::tone;
    let Some(to) = fields.color(RESULT_PICKED) else { return };
    let from = fields.color("color").unwrap_or([0.0; 3]);
    let (hue, saturation, lightness) = tone::replace_color_shift(from, to);
    for (key, v) in [("hue", hue), ("saturation", saturation), ("lightness", lightness)] {
        fields.set(key, f64::from(v.round()));
    }
    fields.remove(RESULT_PICKED);
}

/// Replace Color's Result swatch (#6278): the sampled colour after the Hue, Saturation and Lightness shift.
fn result_row() -> Param {
    Param::custom("result", Label::from(tl!("Result")), |ui, fields, cx| {
        apply_picked_result(fields);
        let rgb = result_color(fields);
        let color = Srgba::from_rgb_array(rgb);
        let row = Row::new().show(ui, |ui, _| {
            let swatch = Swatch::new(Label::from(tl!("Result")), Mixed::Same(color)).picker(RESULT_PICKED).id_salt("result").show(ui);
            Text::new(color.to_hex()).role(TypeRole::Mono).show(ui);
            swatch.pick_color.is_some()
        });
        // The row writes nothing itself: the picker opens on the shown Result and answers into `resultPicked`.
        if row.inner == Some(true) {
            cx.pick_color(RESULT_PICKED, color);
        }
        row.output
    })
}

/// The sample tool the dialog has armed; `None` when none is.
fn armed_tool(fields: &DialogFields) -> Option<SampleTool> {
    match fields.text(SAMPLE_TOOL)? {
        "sample" => Some(SampleTool::Sample),
        "add" => Some(SampleTool::Add),
        "subtract" => Some(SampleTool::Subtract),
        _ => None,
    }
}

/// The points a sampling key holds, as the command reads them.
fn points_at(fields: &DialogFields, key: &str) -> Vec<[f64; 2]> {
    fields.get(key).and_then(|v| serde_json::to_value(v).ok()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// The samples the dialog holds: `points`, `subtractPoints` and their click `order`.
fn samples_of(fields: &DialogFields) -> ColorSamples {
    let order: Vec<SampleSign> =
        fields.get("order").and_then(|v| serde_json::to_value(v).ok()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let mut samples = ColorSamples::default();
    samples.add = points_at(fields, "points");
    samples.subtract = points_at(fields, "subtractPoints");
    samples.order = order;
    samples
}

/// Sample the merged image at document point `at` into Replace Color's "From" colour.
/// Returns true when the press was consumed, even off-image or over transparency, where nothing
/// changes and the dropper stays armed (like the Curves picker). `false` when `id` is no Replace Color with a dropper armed.
/// With the Add to Sample dropper (or Shift) the press adds a sample, with Subtract from
/// Sample (or Alt) it subtracts one, as in Photoshop and Select › Color Range (#6280); the one rule is
/// [`ColorSamples::pick`].
pub(crate) fn replace_color_sample(app: &mut PhotocraftApp, id: DialogId, at: [f64; 2], mods: Mods) -> bool {
    let Some((tool, mut samples)) = app
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .filter(|d| d.key() == Some(REPLACE_COLOR))
        .and_then(|d| Some((armed_tool(d.fields())?, samples_of(d.fields()))))
    else {
        return false;
    };
    let Some(rgb) = crate::canvas::composite_color(app, at[0], at[1]) else { return true };
    let Some(size) = app.session.active().map(|st| [st.doc.size.width, st.doc.size.height]) else { return true };
    // A first Add to Sample, before any sample, starts from the clicked colour too: one point matches through
    // `color`, and Color Range's matcher starts its range there as well.
    let effective = tool.with_mods(mods);
    let sets_color = effective == SampleTool::Sample || (effective == SampleTool::Add && samples.add.is_empty());
    // Where it was picked: Localized Color Clusters match the colour near this point (#4457); added and
    // subtracted samples go to `points` / `subtractPoints` in click order.
    samples.pick(at, size, tool, mods);
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return true };
    // PLAN: the sheet names `set_json_field`; these keys have no row, which `set_json_field` refuses, so the typed `set_field` (dl.K70) writes them.
    dialog.set_field("points", FieldValue::Json(json!(samples.add)));
    dialog.set_field("subtractPoints", FieldValue::Json(json!(samples.subtract)));
    dialog.set_field("order", FieldValue::Json(json!(samples.order)));
    if sets_color {
        dialog.answer_eyedropper("color", Srgba::from_rgb_array(rgb));
    }
    true
}

// --- HDR Toning ------------------------------------------------------------------------------------------------

/// HDR Toning's Method menu, in the reference application's order with Local Adaptation the default, and the rows
/// each method shows (#14725): Local Adaptation all of them, Exposure and Gamma only those two, the other two a note.
fn hdr_toning(params: &mut Vec<Param>) {
    const LOCAL: &str = "localAdaptation";
    const EXPOSURE_GAMMA: &str = "exposureGamma";
    let options = vec![
        (EXPOSURE_GAMMA.to_owned(), Label::from(tl!("Exposure and Gamma"))),
        ("highlightCompression".to_owned(), Label::from(tl!("Highlight Compression"))),
        ("equalizeHistogram".to_owned(), Label::from(tl!("Equalize Histogram"))),
        (LOCAL.to_owned(), Label::from(tl!("Local Adaptation"))),
    ];
    let method = Param::new("method", Label::from(tl!("Method")), ParamKind::choice(options, Some(LOCAL.into())));
    params.retain(|p| p.key != "method");
    for p in params.iter_mut() {
        *p = match p.key.as_str() {
            "exposure" | "gamma" => p.clone().visible_when_in("method", [LOCAL, EXPOSURE_GAMMA]),
            _ => p.clone().visible_when("method", LOCAL),
        };
    }
    params.insert(0, method);
    let note = Param::custom(HDR_NO_OPTIONS, Label::Empty, |ui, _, _| ui.label(tl!("There are no options for this HDR Toning method")))
        .visible_when_in("method", ["highlightCompression", "equalizeHistogram"])
        .not_remembered();
    params.insert(1, note);
}

// --- Radial Blur -----------------------------------------------------------------------------------------------

/// Radial Blur's centre is one point row, shown for the zoom method. `centerX` and `centerY` stay the command's
/// keys; the family splits the point back into them.
fn radial_blur(params: &mut Vec<Param>) {
    let at = params.iter().position(|p| p.key == "centerX").unwrap_or(params.len());
    params.retain(|p| !matches!(p.key.as_str(), "centerX" | "centerY"));
    // Point rows store percentages. The command uses fractions, with the same midpoint.
    let centre = Param::new("center", Label::from(tl!("Center")), ParamKind::point([50.0, 50.0])).visible_when("method", "zoom");
    params.insert(at.min(params.len()), centre);
}

#[cfg(test)]
mod color_settings_gray_spot_list_tests {
    use super::*;
    use craft::ui::patterns::form_dialogs::{ParamDialog, set_param_field};
    use craft::ui::testing::Fixture;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn gray_builtins_use_descriptions_in_working_space_order() {
        let mut params = vec![Param::new("workingGray", "Gray", ParamKind::choice(vec![], Some("dot-gain-20-compat".into())))];
        color_settings_gray_spot(&mut params);
        let ParamKind::Choice { options, default, .. } = &params[0].kind else { panic!("Gray remains a choice") };
        assert_eq!(default.as_deref(), Some("dot-gain-20-compat"));
        assert_eq!(options.len(), 8);
        for ((id, label), builtin) in options.iter().zip(Builtin::GRAY_WORKING_SPACES) {
            assert_eq!(id, builtin.id());
            assert_eq!(label.as_str(), builtin.description());
        }
    }

    #[test]
    fn gray_first_open_keeps_installed_profiles_after_builtins_without_duplication() {
        let installed =
            vec![("D:/Profiles/Studio Gray.ICC".to_owned(), Label::from("Studio Gray")), ("/profiles/press-gray.icm".to_owned(), Label::from("Press Gray"))];
        let mut options = vec![("sgray".into(), Label::from("old builtin label"))];
        options.extend(installed.clone());
        // params() has already appended installed_choices before custom_rows is called.
        let selected = installed[0].0.clone();
        let mut params = vec![Param::new("workingGray", "Gray", ParamKind::choice(options, Some(selected.clone())))];
        for _ in 0..2 {
            color_settings_gray_spot(&mut params);
            let ParamKind::Choice { options, default, .. } = &params[0].kind else { panic!("Gray remains a choice") };
            assert_eq!(default.as_deref(), Some(selected.as_str()), "the installed selection is preserved");
            assert_eq!(options.len(), Builtin::GRAY_WORKING_SPACES.len() + installed.len());
            for ((id, label), builtin) in options.iter().zip(Builtin::GRAY_WORKING_SPACES) {
                assert_eq!(id, builtin.id());
                assert_eq!(label.as_str(), builtin.description());
            }
            for ((id, label), (path, description)) in options[Builtin::GRAY_WORKING_SPACES.len()..].iter().zip(&installed) {
                assert_eq!(id, path);
                assert_eq!(label.as_str(), description.as_str());
            }
        }
    }

    #[test]
    fn spot_dropdown_keeps_a_custom_numeric_value_and_selects_presets_as_numbers() {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        values.borrow_mut().set("spotDotGain", 12.5);
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            ParamDialog::new("spot-list-test", "Color Settings", vec![spot_dot_gain_row("Spot".into())]).values(Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        fixture.settle();
        assert_eq!(values.borrow().number("spotDotGain"), Some(12.5));
        assert!(fixture.texts().iter().any(|text| text.text == "Custom (12.5%)"));
        let select = fixture.by_label("Spot").expect("Spot dropdown");
        fixture.click(&select).settle();
        for label in ["Dot Gain 10%", "Dot Gain 15%", "Dot Gain 20%", "Dot Gain 25%", "Dot Gain 30%", "Custom (12.5%)"] {
            assert!(fixture.by_label(label).is_some(), "listed {label}");
        }
        let choice = fixture.by_label("Dot Gain 25%").unwrap();
        fixture.click(&choice).settle();
        assert_eq!(values.borrow().number("spotDotGain"), Some(25.0));
        assert!(matches!(values.borrow().get("spotDotGain"), Some(FieldValue::Number(_))));
    }

    #[test]
    fn spot_custom_editor_commits_a_new_gain_and_reopens_it() {
        // Confirming the dialog changes the compositor's process-wide gain. Keep that change
        // isolated from channel-preview tests, including under the plain Cargo test runner.
        const CHILD: &str = "PHOTOCRAFT_CUSTOM_SPOT_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let test = format!("{module}::spot_custom_editor_commits_a_new_gain_and_reopens_it");
            let result = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--nocapture"]).env(CHILD, "1").output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(result.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&result.stderr));
            return;
        }

        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        use photocraft_engine::color_cmds::ColorExt;
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let mut h = Harness::builder()
            .with_size(egui::vec2(1440.0, 1100.0))
            .with_step_dt(1.0 / 60.0)
            .with_context(app.ctx().clone())
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        let ctx = h.ctx.clone();
        let command = "edit.colorSettings";
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(4);
        let spot = h
            .query_all_by_role(Role::ComboBox)
            .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Spot")))
            .expect("Spot preset menu");
        assert_eq!(spot.accesskit_node().value().as_deref(), Some("Dot Gain 20%"));
        spot.click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListBoxOption, "Custom").click();
        h.run_steps(4);

        let editor = "Spot Dot Gain";
        h.get_by_role_and_label(Role::SpinButton, editor).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        let decimal = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
        h.event(egui::Event::Text(format!("12{decimal}5")));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, editor).accesskit_node().numeric_value(), Some(12.5));
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "OK confirms the dialog");
        assert_eq!(h.state().session.color().settings.spot_dot_gain, 12.5);

        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, editor).accesskit_node().numeric_value(), Some(12.5));

        h.get_by_role_and_label(Role::SpinButton, editor).click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.event(egui::Event::Text("60".into()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        let alert = h.get_by_role_and_label(Role::AlertDialog, "Color Settings");
        let description = alert.accesskit_node().description().unwrap_or_default();
        assert!(description.contains("Closest value inserted"), "{description}");
        assert!(description.contains("49"), "{description}");
        alert.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, editor).accesskit_node().numeric_value(), Some(49.0));
    }

    #[test]
    fn spot_automation_stays_numeric_and_rejects_invalid_values() {
        let params = vec![spot_dot_gain_row("Spot".into())];
        let mut fields = DialogFields::new();
        set_param_field(&params, &mut fields, "spotDotGain", json!(12.375)).unwrap();
        assert_eq!(fields.number("spotDotGain"), Some(12.375));
        for bad in [json!(-1), json!(50), json!("20"), json!(true), Value::Null] {
            assert!(set_param_field(&params, &mut fields, "spotDotGain", bad).is_err());
            assert_eq!(fields.number("spotDotGain"), Some(12.375));
        }
    }
}
