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
use craft::cms::ColorSpace;
use craft::cms::lutfile::write_cube;
use craft::color_ui::ui::{LutChoice, LutPicker, LutPickerOutput};
use craft::imaging::ui::color_range::{ColorSamples, SampleSign, SampleTool};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::{Checkbox, Swatch};
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::EyedropperRequest;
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

/// `p` with a separator line between its built-in profiles and the installed ones after them (#9851), so a long menu
/// shows where the installed group starts. A menu without installed profiles, or one of `cmd` that lists none
/// ([`installed_filter`]), stays as it is.
pub(super) fn separate_installed(cmd: &str, p: Param) -> Param {
    let ParamKind::Choice { options, .. } = &p.kind else { return p };
    if installed_filter(cmd, &p.key).is_none() {
        return p;
    }
    let built_in = options.iter().take_while(|(id, _)| !is_installed_id(id)).count();
    if built_in == 0 || built_in == options.len() {
        return p;
    }
    p.separated_at(built_in)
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
            *p = separate_installed(command, p.clone());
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

/// The `source` value while the statistics Load Statistics… read are the source.
pub(crate) const STATISTICS_SOURCE: &str = "file";
/// The loaded statistics file, as base64: the command's `statisticsData` while `source` is [`STATISTICS_SOURCE`].
pub(crate) const STATISTICS_DATA: &str = "statisticsData";
/// Whether the loaded statistics file holds its source's selection statistics, for the Use Selection boxes.
pub(crate) const STATISTICS_SELECTION: &str = "__statisticsSelection";
/// The row of the Load Statistics… and Save Statistics… buttons, and the actions they ask the host for.
const STATISTICS_BUTTONS: &str = "__matchColorStatistics";
const LOAD_STATISTICS: &str = "matchColor.loadStatistics";
pub(super) const SAVE_STATISTICS: &str = "matchColor.saveStatistics";
/// Largest statistics file Load Statistics… reads: the statistics are 54 bytes, the rest a small thumbnail.
const MAX_STATISTICS_BYTES: u64 = 1 << 20;

/// Match Color's source document and the source layer of it, from the documents open now, and the image statistics
/// buttons (#25768). The layer row reads the document `source` names, so it follows the menu.
///
/// Load Statistics… adds the last Source entry "Statistics File" and selects it; the entry stays while the dialog is
/// open. With it selected the Layer menu and Save Statistics… are greyed.
fn match_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let documents = app.session.documents();
    let names: Arc<Vec<String>> = Arc::new(documents.iter().map(|st| st.doc.name.clone()).collect());
    let label = Label::from(tl!("Source"));
    let name = label.clone();
    let source = Param::custom("source", label, move |ui, fields, _| {
        let loaded = fields.text(STATISTICS_DATA).is_some_and(|data| !data.is_empty());
        let held = fields.text("source").map(str::to_owned).or_else(|| fields.int("source").map(|i| i.to_string()));
        // Entries are numbered as the documents are; the statistics file takes a number no document can hold.
        let file_entry = i64::MAX;
        let shown = match held.as_deref() {
            Some(STATISTICS_SOURCE) if loaded => file_entry,
            Some(text) => text.parse::<i64>().ok().filter(|i| *i >= 0).unwrap_or(-1),
            None => -1,
        };
        // The documents open now, as the dialog's refresh lists them: an index it moved after a document closed
        // is named as the document it holds. The names from the opening serve until the first refresh.
        let listed: Vec<String> = match fields.get("__docs") {
            Some(FieldValue::Json(Value::Array(docs))) => docs.iter().map(|name| name.as_str().unwrap_or_default().to_owned()).collect(),
            _ => names.to_vec(),
        };
        let names = &listed;
        let mut entries = vec![Entry::new(-1i64, Label::from(tl!("None")))];
        entries.extend(names.iter().zip(0i64..).map(|(document, i)| Entry::new(i, Label::from(document.clone()))));
        // A source that closed stays named as unavailable, rather than reading as another document or None.
        if shown != file_entry && usize::try_from(shown).is_ok_and(|i| i >= names.len()) {
            entries.push(Entry::new(shown, Label::from(tl!("Closed document"))));
        }
        if loaded {
            entries.push(Entry::new(file_entry, Label::from(tl!("Statistics File"))));
        }
        let out = Select::new(name.clone(), Bind::given(shown), &entries).show(ui);
        if let Some(picked) = out.value().copied() {
            let text = if picked == file_entry { STATISTICS_SOURCE.to_owned() } else { picked.to_string() };
            set_match_color_source(fields, &text);
        }
        out.response().clone()
    })
    .opens_with("-1")
    .companions([STATISTICS_DATA])
    .on_set(|fields, key, value| {
        if key == STATISTICS_DATA {
            // The bytes of a statistics file, as Load Statistics… keeps them; `null` forgets the file.
            return match value {
                Value::Null => {
                    fields.remove(STATISTICS_DATA);
                    fields.remove(STATISTICS_SELECTION);
                    if fields.text("source") == Some(STATISTICS_SOURCE) {
                        set_match_color_source(fields, "-1");
                    }
                    Ok(())
                }
                Value::String(data) => {
                    let file = photocraft_engine::adjust_cmds::decode_statistics_data(&data)?;
                    fields.set(STATISTICS_SELECTION, file.selection.is_some());
                    fields.set(STATISTICS_DATA, data);
                    set_match_color_source(fields, STATISTICS_SOURCE);
                    Ok(())
                }
                _ => Err("Statistics data must be base64 text".into()),
            };
        }
        let text = match &value {
            Value::String(text) => text.clone(),
            Value::Number(index) => index.to_string(),
            _ => return Err("Source must be a document index".into()),
        };
        let file = text == STATISTICS_SOURCE && fields.text(STATISTICS_DATA).is_some_and(|data| !data.is_empty());
        if !file && text.parse::<i64>().map_or(true, |index| index < -1) {
            return Err(format!("`source` can't take {value}"));
        }
        set_match_color_source(fields, &text);
        Ok(())
    });
    // The source row keeps its place among the rows.
    match params.iter().position(|p| p.key == "source") {
        Some(at) => params[at] = source,
        None => params.push(source),
    }
    // The command's own statistics parameters are no rows: the buttons below stand for them.
    params.retain(|p| !matches!(p.key.as_str(), STATISTICS_DATA | "saveStatistics"));
    for (key, label) in [
        ("useSelectionInSource", tl!("Use Selection in Source to Calculate Colors")),
        ("useSelectionInTarget", tl!("Use Selection in Target to Calculate Adjustment")),
    ] {
        if let Some(param) = row(params, key) {
            *param = match_color_selection_checkbox(key, Label::from(label));
        }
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
    params.push(statistics_buttons());
}

/// Writes Match Color's `source`. A layer belongs to the source that was chosen: another source returns the layer to
/// Merged.
fn set_match_color_source(fields: &mut DialogFields, source: &str) {
    if fields.text("source") != Some(source) {
        fields.remove("sourceLayer");
    }
    fields.set("source", source);
}

/// Image Statistics: Load Statistics… and Save Statistics…, as the reference application's group has them. Save is
/// greyed while the source is a statistics file. The host answers the presses ([`match_color_statistics_action`]).
fn statistics_buttons() -> Param {
    Param::custom(STATISTICS_BUTTONS, Label::from(tl!("Image Statistics")), |ui, fields, cx| {
        let from_file = fields.text("source") == Some(STATISTICS_SOURCE);
        Row::new()
            .show(ui, |ui, _| {
                if clicked(&Button::new(tl!("Load Statistics…")).id_salt("load-statistics").show(ui)) {
                    cx.request_action(LOAD_STATISTICS);
                }
                if clicked(&Button::new(tl!("Save Statistics…")).enabled(!from_file).id_salt("save-statistics").show(ui)) {
                    cx.request_action(SAVE_STATISTICS);
                }
            })
            .output
    })
}

/// Answers the Image Statistics buttons of the Match Color dialog `id`.
pub(crate) fn match_color_statistics_action(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    let is_match_color = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|dialog| dialog.key() == Some(MATCH_COLOR));
    let done = match action {
        LOAD_STATISTICS if is_match_color => load_statistics(app, id),
        SAVE_STATISTICS if is_match_color => save_statistics(app, id),
        _ => return,
    };
    if let Err(error) = done
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, error);
    }
}

/// Load Statistics…: asks for a statistics file, checks it as the command will, keeps its bytes in the dialog and
/// makes "Statistics File" the source. A file that cannot be used is reported and the dialog stays as it was.
fn load_statistics(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let serial = app.framework.dialogs.open_serial(id).ok_or("the Match Color dialog closed")?;
    app.pick_file_bytes_limited(&["sta"], MAX_STATISTICS_BYTES, move |app, file| {
        if app.framework.dialogs.open_serial(id) != Some(serial) {
            return Ok(Value::Null);
        }
        let (name, bytes) = file?;
        take_statistics(app, id, &name, &bytes)
    })
}

/// Makes the statistics file `bytes` (named `name`) the source of the Match Color dialog `id`, once it reads as the
/// command will read it.
pub(crate) fn take_statistics(app: &mut PhotocraftApp, id: DialogId, name: &str, bytes: &[u8]) -> Result<Value, String> {
    let shown = crate::file_open::display_name(name);
    let file = photocraft_engine::adjust_cmds::read_statistics_file(bytes).map_err(|error| format!("{shown}: {error}"))?;
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).ok_or("the Match Color dialog closed")?;
    dialog.set_field(STATISTICS_SELECTION, FieldValue::Bool(file.selection.is_some()));
    dialog.set_field(STATISTICS_DATA, FieldValue::Text(photocraft_engine::paint::tile::b64_encode(bytes)));
    dialog.clear_field("sourceLayer");
    dialog.set_field("source", FieldValue::Text(STATISTICS_SOURCE.to_owned()));
    app.ui.status_error = false;
    app.ui.status = crate::i18n::fmt(tl!("Loaded image statistics from {file}"), &[("file", &shown)]);
    Ok(Value::Null)
}

/// Save Statistics…: has the command answer with the statistics file of the dialog's source (`saveStatistics`),
/// then asks where to write and lays the bytes at the chosen path through the app's writer. The statistics are
/// those of the source at the press: what changes while the file dialog is up does not reach the file, and a source
/// that cannot be saved is reported before a name is asked for.
fn save_statistics(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let serial = app.framework.dialogs.open_serial(id).ok_or("the Match Color dialog closed")?;
    let bytes = statistics_bytes(app, id)?;
    app.pick_save("Untitled.STA", move |app, path| {
        if app.framework.dialogs.open_serial(id) != Some(serial) {
            return Ok(Value::Null);
        }
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!("Saved image statistics to {file}"), &[("file", &crate::file_open::display_name(&path))]);
        Ok(json!({ "path": path }))
    })
}

/// The statistics file of the source the Match Color dialog `id` holds now, from the command (`saveStatistics`).
pub(crate) fn statistics_bytes(app: &mut PhotocraftApp, id: DialogId) -> Result<Vec<u8>, String> {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).ok_or("the Match Color dialog closed")?;
    let mut params = app.with_mask_target(MATCH_COLOR, super::command_params(MATCH_COLOR, dialog.fields()));
    params["saveStatistics"] = json!(true);
    let saved = app.run(MATCH_COLOR, params)?;
    saved["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or_else(|| "the command returned no statistics".into())
}

fn match_color_selection_checkbox(key: &'static str, label: Label) -> Param {
    Param::custom(key, label.clone(), move |ui, fields, _| {
        let (enabled, checked) = super::match_color_selection_checkbox(fields, key);
        let shown = Checkbox::new(Bind::given(checked)).label(label.clone()).id_salt(key).enabled(enabled).show(ui);
        if let Some(value) = shown.value().copied() {
            super::set_match_color_selection_checkbox(fields, key, value);
        }
        shown.response().clone()
    })
    .full_width()
    .opens_with(false)
    .on_set(|fields, key, value| {
        let checked = value.as_bool().ok_or("Use Selection requires a boolean")?;
        super::set_match_color_selection_checkbox(fields, key, checked);
        Ok(())
    })
}

/// The source layer a form holds: the row's own choice, or the id a caller set through the row's key.
fn layer_ref(fields: &DialogFields) -> Option<i64> {
    fields.int("sourceLayer")
}

// --- Replace Color ---------------------------------------------------------------------------------------------

/// Replace Color (#4143): the "From" colour starts as the foreground and is sampled from the image with the
/// canvas droppers; the Result swatch shows the colour after the shift.
///
/// The rows stand as in the reference application (#26058): the droppers, Localized Color Clusters under them and
/// the Color swatch to their right; Fuzziness and Range; Hue, Saturation and Lightness with the Result swatch to
/// their right. The buttons and Preview stand in a column beside the rows (`filter_dialog::layout_of`).
fn replace_color(app: &PhotocraftApp, params: &mut Vec<Param>) {
    let fg = app.session.tools.foreground;
    retype(params, "color", |_| ParamKind::color(Some([fg[0], fg[1], fg[2]])));
    // Each run starts from the current foreground with no replacement applied.
    for key in ["color", "hue", "saturation", "lightness"] {
        if let Some(p) = row(params, key) {
            *p = p.clone().not_remembered();
        }
    }
    // Range only applies with Localized Color Clusters on, as in Photoshop.
    if let Some(range) = row(params, "range") {
        *range = range.clone().enabled_when("localized", true);
    }
    // The Color swatch moves after Localized Color Clusters and stands beside it.
    if let Some(at) = params.iter().position(|p| p.key == "color") {
        let color = params.remove(at).beside_previous();
        let after = params.iter().position(|p| p.key == "localized").map_or(at, |i| i + 1);
        params.insert(after.min(params.len()), color);
    }
    let first = params.iter().position(|p| p.key == "localized").unwrap_or(0);
    params.insert(first, droppers_row());
    // Hue, Saturation and Lightness, and the Result swatch beside all three: two untitled sections side by side.
    if let Some(hue) = params.iter().position(|p| p.key == "hue") {
        params.insert(hue, Param::section_end(SHIFT_SECTION));
    }
    params.push(Param::section_end(RESULT_SECTION).beside());
    params.push(result_row());
}

/// The untitled sections of Replace Color's bottom block: the Hue, Saturation and Lightness rows, and the Result swatch.
const SHIFT_SECTION: &str = "section:replaceColorShift";
const RESULT_SECTION: &str = "section:replaceColorResult";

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
        // The swatch alone, as in the reference application: no hexadecimal text beside it (#26058).
        let swatch = Swatch::new(Label::from(tl!("Result")), Mixed::Same(color)).picker(RESULT_PICKED).id_salt("result").show(ui);
        // The row writes nothing itself: the picker opens on the shown Result and answers into `resultPicked`.
        if swatch.pick_color.is_some() {
            cx.pick_color(RESULT_PICKED, color);
        }
        swatch.response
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
    let effective = tool.with_mods(mods);
    // Where it was picked: Localized Color Clusters match the colour near this point (#4457); added and
    // subtracted samples go to `points` / `subtractPoints` in click order.
    samples.pick(at, size, tool, mods);
    // Plain Eyedropper and the first Add to Sample show the clicked colour; further Add to Sample clicks
    // show the centre of the Lab bounding box spanning all added samples (#26056). Subtract keeps the
    // existing swatch.
    let swatch = match effective {
        SampleTool::Sample => Some(rgb),
        SampleTool::Add if samples.add.len() <= 1 => Some(rgb),
        SampleTool::Add => {
            let labs: Vec<[f32; 3]> =
                samples.add.iter().filter_map(|p| crate::canvas::composite_color(app, p[0], p[1])).map(photocraft_color::convert::srgb_to_lab).collect();
            let centre = photocraft_algo::selection::LabRange::spanning(&labs)
                .map(|r| if r.lo == r.hi { rgb } else { photocraft_color::convert::lab_to_srgb([0, 1, 2].map(|k| 0.5 * (r.lo[k] + r.hi[k]))) });
            Some(centre.unwrap_or(rgb))
        }
        _ => None,
    };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return true };
    // PLAN: the sheet names `set_json_field`; these keys have no row, which `set_json_field` refuses, so the typed `set_field` (dl.K70) writes them.
    dialog.set_field("points", FieldValue::Json(json!(samples.add)));
    dialog.set_field("subtractPoints", FieldValue::Json(json!(samples.subtract)));
    dialog.set_field("order", FieldValue::Json(json!(samples.order)));
    if let Some(swatch) = swatch {
        dialog.answer_eyedropper("color", Srgba::from_rgb_array(swatch));
    }
    // The plain eyedropper also changes the foreground, independently of OK or Cancel.
    // The first Add sets the dialog swatch too, but never changes the foreground.
    if effective == SampleTool::Sample
        && let Err(err) = app.run("tools.setColors", json!({"foreground": rgb}))
    {
        crate::notices::error(app, err);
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
#[path = "replace_color_swatch_tests.rs"]
mod replace_color_swatch_tests;
