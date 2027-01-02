use std::collections::HashMap;
use std::sync::Arc;

use super::dispatch::no_params;
use super::{PhotocraftApp, Value, json};
use crate::dialogs::image_processor_ui;
use crate::file_dialog::PickedFile;
use craft::host::{Host, PickId, PickRequest};
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;
use craft::ui::patterns::blend_keys::BlendKeyEntry;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult, set_param_field};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use craft::ui::runtime::requests::PathKind;
use craft::ui::value_drag::SliderScale;
use photocraft_engine::EngineError;
use photocraft_engine::actions_cmds::ActionsExt;

#[path = "artboard_export_options.rs"]
mod artboard_export_options;
pub(crate) use artboard_export_options::nest as nest_artboard_export_options;
#[path = "artboard_name_options.rs"]
mod artboard_name_options;
#[path = "layer_comps_export_options.rs"]
mod layer_comps_export_options;
pub(crate) use artboard_name_options::strip as strip_artboard_name_options;
#[path = "calculations_sources.rs"]
mod calculations_sources;
pub(crate) use calculations_sources::{nest as nest_calculations_sources, resolve as resolve_calculations_sources};
pub(crate) use layer_comps_export_options::nest as nest_layer_comps_export_options;

// ---------- dialogs and pickers in front of engine commands ----------

/// The command ids whose dialog is a hosted parameter form built by [`params_for`] (Open EXR Parts included).
/// The dialogs area's `PARAM_FAMILIES` row owns exactly these.
const FORM_COMMANDS: [&str; 21] = [
    "file.openExrParts",
    "layer.videoLayers.interpretFootage",
    "timeline.setProps",
    "file.automate.fitImage",
    "file.automate.conditionalModeChange",
    "file.export.layersToFiles",
    "file.export.layerCompsToFiles",
    "file.export.artboardsToFiles",
    "file.export.artboardsToPdf",
    "file.export.dataSetsAsFiles",
    "layer.new.artboard",
    "file.export.colorLookupTables",
    "file.automate.photomerge",
    "file.automate.mergeToHdrPro",
    "file.automate.lensCorrection",
    "file.scripts.imageProcessor",
    "file.automate.batch",
    "select.saveSelection",
    "select.loadSelection",
    "image.applyImage",
    "image.calculations",
];

/// What the app does once Photomerge's result is in, from the dialog or a background job (#14095): when some or all
/// images could not be aligned (the result's `warning`; the names are in `failed`), the user gets the reference's
/// alert with OK. The merged document is open either way.
pub(crate) fn photomerge_landed(app: &mut PhotocraftApp, command: &str, result: &Value) {
    if command == "file.automate.photomerge" && result.get("warning").is_some_and(Value::is_string) {
        let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::photo_cmds::PHOTOMERGE_UNALIGNED));
    }
}

/// Whether `key` is the command id of a form this file opens.
pub(crate) fn is_form(key: &str) -> bool {
    FORM_COMMANDS.contains(&key)
}

/// The reply of a command that opened a dialog.
fn opened(id: DialogId) -> Value {
    json!({"dialog": id.value().to_string()})
}

/// Refuses a chosen `path` that can't be opened as a file. The command would first end an empty Type Mask, wait on
/// a named pipe and import a folder as an image sequence.
fn check_footage_file(path: &str) -> Result<(), EngineError> {
    let opened = photocraft_format::read::open_regular_file(std::path::Path::new(path));
    opened.map(drop).map_err(|e| EngineError::Other(format!("{path}: {e}")))
}

/// After a footage command: its warnings and the Timeline panel, when it worked.
fn footage_imported(app: &mut PhotocraftApp, path: &str, result: Option<&Value>, show_timeline: bool) {
    if let Some(value) = result {
        // #11113: footage salvaged from a truncated GIF or WebP must say so.
        let what = crate::i18n::fmt(crate::i18n::t("Imported {name}"), &[("name", &crate::file_open::display_name(path))]);
        crate::notices::footage_warnings(app, value, &what);
        if show_timeline && app.session.active().is_some_and(|d| d.doc.timeline.is_some()) {
            let _ = crate::panel_docking::show_panel(app, "timeline", Some(true));
        }
    }
    app.sync_views();
}

/// Opens the hosted parameter form of command `id`. `fixed` holds values the command needs that no row edits.
fn open_form(app: &mut PhotocraftApp, id: &str, title: &str, params: Vec<Param>, fields: DialogFields, fixed: Value) -> DialogId {
    let title = match id {
        DATA_SETS => Label::from(tl!("Export Data Sets as Files")),
        "layer.new.artboard" => Label::from(tl!("New Artboard")),
        // The reference application's title (#13971).
        "file.export.layersToFiles" => Label::from(tl!("Export Layers To Files")),
        TIMELINE_FRAME_RATE => Label::from(tl!("Timeline Frame Rate")),
        _ => crate::dialogs::filter_dialog::title_of(title),
    };
    open_form_label(app, id, title, params, fields, fixed)
}

/// [`open_form`] with its title already built (File Info's document name, #13824).
fn open_form_label(app: &mut PhotocraftApp, id: &str, title: Label, params: Vec<Param>, mut fields: DialogFields, mut fixed: Value) -> DialogId {
    let lens_batch = id == crate::dialogs::lens_batch_ui::COMMAND;
    if lens_batch {
        use craft::ui::dialog::StackDialog as _;
        use craft::ui::patterns::form_dialogs::HostedParamDialog;
        // Replacing this instance queues an old Cancel under the same capture key. Keep its
        // actual opening (including generic-editor provenance) rather than erasing its owner.
        let dialogs = &app.framework.dialogs;
        if let Some(open) = dialogs.stack().ids().find(|open| dialogs.get_by_id::<HostedParamDialog>(*open).is_some_and(|dialog| dialog.key() == Some(id))) {
            return open;
        }
        crate::dialogs::lens_batch_ui::opened(app.ctx());
        for key in LENS_BATCH_KEPT {
            if let Some(value) = app.ui.lens_batch_kept.get(key) {
                fields.set(key, value.clone());
            }
        }
        // Distinguish this menu form from an Actions step editor of the same command.
        fixed = json!({"lensBatchMenu": true});
    }
    let key = id.to_owned();
    let image_processor = id == image_processor_ui::COMMAND;
    let calculations = id == crate::dialogs::calculations_ui::COMMAND;
    let sources = calculations.then(|| calculations_sources::Sources::new(app)).flatten();
    let fixed = sources.as_ref().map_or_else(|| fixed.clone(), |sources| sources.capture(fixed.clone()));
    if image_processor {
        image_processor_ui::settings_opened(app.ctx());
    }
    // Data Sets can return an OK command result while the export is still waiting for a missing-image answer.
    // Its own completion path remembers the values, including the folder and free text.
    open_form_values(app, id, fields, fixed, !lens_batch && id != DATA_SETS && id != TIMELINE_FRAME_RATE, move |fields: &mut DialogFields| {
        derive(&key, fields);
        let rows = rows_for_fields(&key, &params, fields);
        // Data Sets export needs a chosen or remembered destination.
        // Lens Correction greys OK while it has nothing to correct (#13986).
        let ready = (key != DATA_SETS || fields.text("dir").is_some_and(|dir| !dir.trim().is_empty()))
            && (key != crate::dialogs::lens_batch_ui::COMMAND || crate::dialogs::lens_batch_ui::missing(fields).is_none());
        let rows = sources.as_ref().map_or_else(|| rows.clone(), |sources| sources.with_rows(&rows, fields));
        let dialog = ParamDialog::command(key.clone(), title.clone(), rows).ok_enabled(ready).values(Bind::bound(fields));
        if image_processor {
            image_processor_ui::settings_footer(dialog)
        } else if calculations {
            dialog.previews(true)
        } else if key == "file.export.layersToFiles" {
            // Run (default) and Cancel at the top right, beside Destination and File Name Prefix (#13971, #15884).
            dialog.ok_label(Label::from(tl!("Run"))).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
        } else if matches!(key.as_str(), "file.export.artboardsToPdf" | "file.export.layerCompsToFiles") {
            // Run, the default button, as in the reference application (#13951 for Layer Comps to Files).
            dialog.ok_label(Label::from(tl!("Run")))
        } else if key == "file.automate.fitImage" {
            // OK and Cancel stacked right of the Constrain Within group, as in the reference application (#13851).
            dialog.shaped(|dialog| dialog.button_place(ButtonPlace::Side))
        } else if key == "layer.new.artboard" {
            dialog.shaped(|dialog| dialog.button_place(ButtonPlace::Side))
        } else if key == TIMELINE_FRAME_RATE {
            // The number field opens with the current rate selected, ready to type over (#32232).
            dialog.shaped(|dialog| dialog.initial_focus(craft::ui::runtime::focus::Initial::Field))
        } else {
            dialog
        }
    })
}

/// Select form memory while keeping each callback's borrowed fields tied to its returned dialog.
fn open_form_values(
    app: &mut PhotocraftApp,
    id: &str,
    fields: DialogFields,
    fixed: Value,
    remember: bool,
    build: impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static,
) -> DialogId {
    if remember {
        crate::dialogs::params::open_param(app, id, fields, fixed, build)
    } else {
        // The ordinary form memory is persisted; Lens Correction only keeps this run's last OK, and Data Sets as Files remembers its own completed export.
        crate::dialogs::params::open_param_unsaved(app, id, fields, fixed, build)
    }
}

/// Brings a form's shell keys up to date with the values they follow, before each pass, OK and automation write (the
/// form's builder runs at each): a row takes one `visible_when` condition, so a row shown by two values is shown by a
/// shell key that combines them.
fn derive(id: &str, fields: &mut DialogFields) {
    if id == "select.saveSelection" && fields.text("channel").is_some_and(|channel| channel != "new") {
        // OK must not send a name typed before switching to an existing channel.
        fields.set("name", FieldValue::Text(String::new()));
    }
    if id == "layer.new.artboard" {
        crate::dialogs::filter_dialog::artboard_from_layers_preset::derive(fields);
    }
    if id == crate::dialogs::lens_batch_ui::COMMAND {
        crate::dialogs::lens_batch_ui::derive(fields);
    }
    if id == artboard_export_options::COMMAND {
        artboard_export_options::derive(fields);
    }
    if id == artboard_name_options::COMMAND {
        artboard_name_options::derive(fields);
    }
    if id == "image.applyImage" {
        apply_image_additive_derive(fields);
        apply_image_source_derive(fields);
        apply_image_mask_derive(fields);
    }
    if id == crate::dialogs::calculations_ui::COMMAND {
        apply_image_additive_derive(fields);
        apply_image_mask_derive(fields);
    }
    if id == "file.automate.mergeToHdrPro" && fields.text("method") == Some("exposureGamma") && fields.number("gamma").is_some_and(|gamma| gamma > 9.0) {
        fields.set("gamma", FieldValue::Number(9.0));
    }
    if id == TIMELINE_FRAME_RATE
        && let Some(fps) = fields.number("fps")
        && fields.number(TIMELINE_FPS_SEEN) != Some(fps)
    {
        fields.set(TIMELINE_FPS_SEEN, FieldValue::Number(fps));
        fields.set(TIMELINE_FPS_STORED, FieldValue::Number(fps));
        fields.set(TIMELINE_FPS_PRESET, FieldValue::Text(timeline_fps_preset(fps).to_owned()));
    }
}

/// Adjusts rows whose bounds follow another value in `fields` before each pass, OK and automation write.
pub(super) fn rows_for_fields(id: &str, params: &[Param], fields: &DialogFields) -> Vec<Param> {
    let mut rows = params.to_vec();
    if id == "file.automate.mergeToHdrPro" {
        // Gamma reaches 9.99 in Local Adaptation and 9 in Exposure and Gamma, where the engine clamps it (#14016).
        let max = if fields.text("method") == Some("exposureGamma") { 9.0 } else { 9.99 };
        for row in &mut rows {
            if row.key == "gamma" {
                *row = row.clone().bounds(Some(0.01), Some(max));
            }
        }
    }
    rows
}

/// Options named by the user's own text (action and set names): shown as they are.
fn named(list: &[String]) -> Vec<(String, Label)> {
    list.iter().map(|n| (n.clone(), Label::from(n.clone()))).collect()
}

/// Choice options from `(id, label)` pairs whose labels are `tl!` literals at the call site.
fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(*label))).collect()
}

/// Channel and layer options: the engine's fixed ids read as English words, every other name is data.
fn channels(list: &[String]) -> Vec<(String, Label)> {
    let special = |id: &str| -> Option<Label> {
        Some(Label::from(match id {
            "new" => tl!("New"),
            "none" => tl!("None"),
            "merged" => tl!("Merged"),
            "transparency" => tl!("Transparency"),
            "mask" => tl!("Mask"),
            "selection" => tl!("Selection"),
            _ => return None,
        }))
    };
    list.iter().map(|n| (n.clone(), special(n).unwrap_or_else(|| Label::from(n.clone())))).collect()
}

/// A choice row with `default` selected.
fn choice(key: &str, label: &'static str, options: Vec<(String, Label)>, default: &str) -> Param {
    Param::new(key, label, ParamKind::choice(options, Some(default.to_owned())))
}

/// The file formats the exports to files write.
fn export_formats() -> Vec<(String, Label)> {
    opts(&[("png", tl!("PNG")), ("jpg", tl!("JPEG")), ("psd", tl!("PSD")), ("tiff", tl!("TIFF")), ("webp", tl!("WebP")), ("bmp", tl!("BMP"))])
}

/// The reference application's File Type list of Artboards to Files and of Layer Comps to Files, in its order (#13635, #13947). Format names, not
/// translated.
fn artboard_formats() -> Vec<(String, Label)> {
    opts(&[("bmp", "BMP"), ("jpg", "JPEG"), ("pdf", "PDF"), ("psd", "PSD"), ("tga", "Targa"), ("tiff", "TIFF"), ("png8", "PNG-8"), ("png24", "PNG-24")])
}

/// The reference application's Blending list of the channel dialogs, in its order, with a line after Normal, the Darken
/// group, the Lighten group, Hard Mix and Subtract. Add and Subtract have no letter and head their own group.
/// `whole_pixel` lists Darker Color and Lighter Color: the engine blends them for Image ▸ Apply Image (#14478) but
/// not yet for Image ▸ Calculations (#14513).
fn channel_blend_modes(whole_pixel: bool) -> Vec<(BlendKeyEntry<String>, Label)> {
    use photocraft_color::BlendMode;
    let mode = |key: &str, m: BlendMode, label: &'static str| (crate::panels::blend_entry(key.to_owned(), m), Label::from(label));
    let mut modes = vec![
        mode("normal", BlendMode::Normal, tl!("Normal")),
        mode("darken", BlendMode::Darken, tl!("Darken")),
        mode("multiply", BlendMode::Multiply, tl!("Multiply")),
        mode("colorBurn", BlendMode::ColorBurn, tl!("Color Burn")),
        mode("linearBurn", BlendMode::LinearBurn, tl!("Linear Burn")),
    ];
    if whole_pixel {
        modes.push(mode("darkerColor", BlendMode::DarkerColor, tl!("Darker Color")));
    }
    modes.extend([
        mode("lighten", BlendMode::Lighten, tl!("Lighten")),
        mode("screen", BlendMode::Screen, tl!("Screen")),
        mode("colorDodge", BlendMode::ColorDodge, tl!("Color Dodge")),
        mode("linearDodge", BlendMode::LinearDodge, tl!("Linear Dodge (Add)")),
    ]);
    if whole_pixel {
        modes.push(mode("lighterColor", BlendMode::LighterColor, tl!("Lighter Color")));
    }
    modes.extend([
        mode("overlay", BlendMode::Overlay, tl!("Overlay")),
        mode("softLight", BlendMode::SoftLight, tl!("Soft Light")),
        mode("hardLight", BlendMode::HardLight, tl!("Hard Light")),
        mode("vividLight", BlendMode::VividLight, tl!("Vivid Light")),
        mode("linearLight", BlendMode::LinearLight, tl!("Linear Light")),
        mode("pinLight", BlendMode::PinLight, tl!("Pin Light")),
        mode("hardMix", BlendMode::HardMix, tl!("Hard Mix")),
        (BlendKeyEntry::unlettered("add".to_owned()).heads_group().icon(crate::panels::blend_glyph(BlendMode::LinearDodge)), Label::from(tl!("Add"))),
        (BlendKeyEntry::unlettered("subtract".to_owned()).icon(crate::panels::blend_glyph(BlendMode::Subtract)), Label::from(tl!("Subtract"))),
        mode("difference", BlendMode::Difference, tl!("Difference")),
        mode("exclusion", BlendMode::Exclusion, tl!("Exclusion")),
        mode("divide", BlendMode::Divide, tl!("Divide")),
    ]);
    modes
}

/// The Blending row of Image ▸ Apply Image (#14479): the whole reference list, Darker Color and Lighter Color included.
fn apply_image_blending() -> Param {
    Param::new("blending", tl!("Blending"), ParamKind::blend(channel_blend_modes(true), Some("multiply".to_owned())))
}

/// The Blending row of Image ▸ Calculations (#14523): the reference list without Darker Color and Lighter Color until
/// the engine accepts them for Calculations (#14513).
fn calculations_blending() -> Param {
    Param::new("blending", tl!("Blending"), ParamKind::blend(channel_blend_modes(false), Some("multiply".to_owned())))
}

/// A choice id read as words ("colorDodge" is "Color dodge"), translated when the catalog has the sentence.
pub(crate) fn label_of(key: &str) -> String {
    // A name that already reads as text ("iPhone 14 Pro Max", "Web 1920") is not camelCase.
    if key.contains(' ') {
        return tl!(key).to_owned();
    }
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    tl!(&out).to_owned()
}

/// A folder field with its Browse button.
fn folder(key: &str, label: &'static str, default: impl Into<String>) -> Param {
    Param::new(key, label, ParamKind::text(default)).browse(PathKind::Folder)
}

/// The JPEG quality of the exports to files: sent only for a JPEG with the Custom check box on, so an untouched
/// export writes what the command writes with no quality (a quality would also make a WebP lossy).
fn export_quality() -> Param {
    Param::new("quality", tl!("Quality"), ParamKind::optional_number(0.0, 12.0, None, 10.0, 0)).enabled_when("format", "jpg")
}

pub(crate) const LAYER_COMPS_TO_FILES: &str = "file.export.layerCompsToFiles";

/// The boards Export Selected Artboards exports: the selected top-level artboards while an artboard is the active
/// layer, else none (the checkbox is greyed and every board is exported).
fn selected_artboards(app: &PhotocraftApp) -> Vec<u64> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let is_board = |id: &photocraft_doc::LayerId| st.doc.layers.iter().any(|l| l.id == *id && l.artboard().is_some());
    if !st.active_layer.as_ref().is_some_and(is_board) {
        return Vec::new();
    }
    st.selected_layers().iter().copied().filter(is_board).map(|id| id.0).collect()
}

/// Artboards to Files' Export Selected Artboards boards (#13632): [`selected_artboards`], unless a hidden board is
/// among them. That case was not measured, so it keeps the export of every board (the checkbox greyed).
fn selected_visible_artboards(app: &PhotocraftApp) -> Vec<u64> {
    let selected = selected_artboards(app);
    let Some(st) = app.session.active() else { return Vec::new() };
    let hidden = |id: &u64| st.doc.layers.iter().any(|l| l.id.0 == *id && !l.visible);
    if selected.iter().any(hidden) { Vec::new() } else { selected }
}

/// Artboards to PDF's Export Selected Artboards (#13647): a checkbox over the command's own `artboards`, the ids of
/// `selected`. It opens ticked when there are any, else greyed and unticked, and it is set from the selection at every
/// open (a host-drawn row remembers nothing). Unticked, `artboards` is null and the command exports every board.
fn export_selected_artboards(selected: Vec<u64>) -> Param {
    let label = Label::from(tl!("Export Selected Artboards"));
    let ids = Value::from(selected.clone());
    let any = !selected.is_empty();
    let opening = ids.clone();
    let row = Param::custom("artboards", Label::Empty, move |ui, fields, _| {
        let ticked = any && matches!(fields.get("artboards"), Some(FieldValue::Json(Value::Array(_))));
        let out = Checkbox::new(Bind::given(ticked)).label(label.clone()).enabled(any).show(ui);
        match out.value().copied() {
            Some(true) if any => fields.set("artboards", FieldValue::Json(ids.clone())),
            // Kept as null, not removed: a missing key opens ticked again. The command takes null as every board.
            Some(false) => fields.set("artboards", FieldValue::Json(Value::Null)),
            _ => {}
        }
        out.response().clone()
    })
    // Without a row label, so the checkbox names itself, as a check box row does.
    .full_width();
    if any { row.opens_with(FieldValue::Json(opening)) } else { row }
}

/// Layer Comps to Files' remembered destination when it no longer names a folder (deleted, renamed, an unmounted
/// drive): the dialog is built over the default destination instead (#13954), so the opening snapshot Reset restores
/// holds it too. The remembered values take it only while the dialog is built: the saved slot is put back by
/// [`restore_remembered`], so opening the dialog and cancelling keeps a folder that is only offline. An empty
/// destination is left as it is. Returns the remembered values to put back, when they were changed.
fn lend_default_destination(app: &mut PhotocraftApp) -> Option<DialogFields> {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(LAYER_COMPS_TO_FILES));
    let ctx = app.ctx().clone();
    let kept = saved_value::<Option<DialogFields>>(&ctx, &key)?;
    if !kept.text("dir").is_some_and(|dir| !dir.is_empty() && !std::path::Path::new(dir).is_dir()) {
        return None;
    }
    let mut lent = kept.clone();
    lent.set("dir", comps_default_dir(app));
    set_saved_value::<Option<DialogFields>>(&ctx, &key, Some(lent));
    Some(kept)
}

/// Layer Comps to Files' default destination: an unsaved document has no folder, so it starts empty rather than at the
/// app's working folder (#13951). A saved document keeps its own folder.
fn comps_default_dir(app: &PhotocraftApp) -> String {
    if app.session.active().is_some_and(|d| d.path.is_some()) { crate::dialogs::file_forms::default_dir(app) } else { String::new() }
}

/// Puts back the remembered values [`lend_default_destination`] replaced while the dialog was built.
fn restore_remembered(app: &PhotocraftApp, kept: DialogFields) {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(LAYER_COMPS_TO_FILES));
    set_saved_value::<Option<DialogFields>>(app.ctx(), &key, Some(kept));
}

/// A document's name without its extension.
fn stem(name: &str) -> String {
    name.rsplit_once('.').map_or(name, |(a, _)| a).to_owned()
}

/// File › Open EXR Parts…: with `{path}` in the parameters the picker is skipped; without, an EXR is picked first. Then
/// the parts and channel groups that become the layers of one document (a Maya/Arnold render writes one part per AOV).
fn open_exr_parts_dialog(app: &mut PhotocraftApp, params: &Value) -> Option<Result<Value, String>> {
    if let Some(path) = params.get("path").and_then(Value::as_str) {
        return Some(open_exr_parts(app, path));
    }
    Some(app.pick_file_bytes_filtered(&["exr"], |app, name, _bytes| open_exr_parts(app, &name)))
}

/// Reads the parts of the EXR at `path` and opens their form.
fn open_exr_parts(app: &mut PhotocraftApp, path: &str) -> Result<Value, String> {
    let info = app.run("file.exrParts", json!({"path": path})).map_err(|e| e.to_string())?;
    let entries = info.as_array().cloned().unwrap_or_default();
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    let mut rows = vec![
        Param::read_only_text("path", tl!("File"), file),
        choice("view", tl!("View"), opts(&[("both", tl!("Both")), ("left", tl!("Left")), ("right", tl!("Right"))]), "both"),
        Param::new("precomp", tl!("Add beauty precomp from the AOVs"), ParamKind::bool(false)),
    ];
    let mut any = false;
    for e in &entries {
        let kind = e["kind"].as_str().unwrap_or_default();
        let name = e["name"].as_str().unwrap_or_default();
        let channel_count = e["channels"].as_u64().unwrap_or(0);
        let key = format!("{kind}/{name}");
        match kind {
            "part" => {
                let on = !any && channel_count >= 3;
                any |= on;
                let label = format!("{name} ({}×{}, {channel_count} ch)", e["width"].as_u64().unwrap_or(0), e["height"].as_u64().unwrap_or(0));
                rows.push(Param::new(key, label, ParamKind::bool(on)));
            }
            "group" => rows.push(Param::new(key, format!("{name} ({channel_count} ch)"), ParamKind::bool(false))),
            _ => {}
        }
    }
    // Cryptomatte layers are information here (the picker comes separately); they ride along for the control channel.
    let crypto: Vec<Value> = entries.iter().filter(|e| e["kind"] == "cryptomatte").cloned().collect();
    let mut fixed = json!({"path": path});
    if !crypto.is_empty() {
        fixed["cryptomatte"] = Value::Array(crypto);
    }
    let id = open_form(app, "file.openExrParts", "Open EXR Parts…", rows, DialogFields::new(), fixed);
    Ok(opened(id))
}

/// The grid points the Color Lookup export form remembered under its own scope, if it remembers one.
fn remembered_grid(app: &PhotocraftApp, id: &str) -> Option<f64> {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(id));
    saved_value::<Option<DialogFields>>(app.ctx(), &key).and_then(|saved| saved.number("size"))
}

/// The command id the Timeline Frame Rate dialog runs on OK (#32232).
const TIMELINE_FRAME_RATE: &str = "timeline.setProps";
/// The dialog's presets in the reference application's order, followed by a separator and Custom (#32232).
const TIMELINE_FRAME_RATE_PRESETS: [(&str, f64); 12] = [
    ("10", 10.0),
    ("12", 12.0),
    ("12.5", 12.5),
    ("15", 15.0),
    ("23.976", 23.976),
    ("24", 24.0),
    ("25", 25.0),
    ("29.97", 29.97),
    ("30", 30.0),
    ("50", 50.0),
    ("59.94", 59.94),
    ("60", 60.0),
];
const TIMELINE_FPS_PRESET: &str = "__preset";
const TIMELINE_FPS_SEEN: &str = "__fpsSeen";
const TIMELINE_FPS_CUSTOM: &str = "custom";
/// The exact rate `fps` stands for: the timeline's own `f32` rate while the field still shows its rounded opening value,
/// else the rate last picked or typed. OK sends it, so an unchanged confirm is the engine's "same rate" no-op.
const TIMELINE_FPS_STORED: &str = "__fpsStored";

/// The preset ids and `custom`, as the preset row takes them.
fn timeline_fps_ids() -> String {
    TIMELINE_FRAME_RATE_PRESETS.iter().map(|(id, _)| *id).chain([TIMELINE_FPS_CUSTOM]).collect::<Vec<_>>().join(", ")
}

/// An automation write to the preset row, as picking the entry does: the id is kept, and a preset also sets the rate.
fn set_timeline_fps_preset(fields: &mut DialogFields, field: &str, value: Value) -> Result<(), String> {
    if field != TIMELINE_FPS_PRESET {
        return Err(format!("{field} is not set on its own; set fps or {TIMELINE_FPS_PRESET}"));
    }
    let id = value.as_str().ok_or_else(|| format!("{TIMELINE_FPS_PRESET} must be one of {}, not {value}", timeline_fps_ids()))?;
    if id == TIMELINE_FPS_CUSTOM {
        fields.set(TIMELINE_FPS_PRESET, FieldValue::Text(id.to_owned()));
        return Ok(());
    }
    let (_, rate) = TIMELINE_FRAME_RATE_PRESETS
        .iter()
        .find(|(preset, _)| *preset == id)
        .ok_or_else(|| format!("{TIMELINE_FPS_PRESET} must be one of {}, not {value}", timeline_fps_ids()))?;
    fields.set(TIMELINE_FPS_PRESET, FieldValue::Text(id.to_owned()));
    fields.set("fps", FieldValue::Number(*rate));
    fields.set(TIMELINE_FPS_SEEN, FieldValue::Number(*rate));
    fields.set(TIMELINE_FPS_STORED, FieldValue::Number(*rate));
    Ok(())
}

/// Sends the exact rate the `fps` field stands for (see [`TIMELINE_FPS_STORED`]) in place of its rounded text.
pub(crate) fn timeline_frame_rate_params(command: &str, map: &mut serde_json::Map<String, Value>) {
    if command != TIMELINE_FRAME_RATE {
        return;
    }
    // Only while the field still holds the value `derive` last saw: an OK or Enter that lands in the pass that also
    // typed the rate answers before `derive` runs again, with the new `fps` beside the old stored rate.
    let number = |key: &str| map.get(key).and_then(Value::as_f64);
    if number("fps").is_none() || number("fps") != number(TIMELINE_FPS_SEEN) {
        return;
    }
    if let Some(stored) = map.get(TIMELINE_FPS_STORED).filter(|stored| stored.is_number()).cloned() {
        map.insert("fps".into(), stored);
    }
}

/// The preset id that matches `fps` (within half of the field's third decimal), else `"custom"`.
fn timeline_fps_preset(fps: f64) -> &'static str {
    TIMELINE_FRAME_RATE_PRESETS.iter().find(|(_, rate)| (fps - *rate).abs() < 0.0005).map_or(TIMELINE_FPS_CUSTOM, |(id, _)| *id)
}

/// Opens the Timeline Frame Rate modal dialog for the active document's timeline (#32232).
pub(crate) fn open_timeline_frame_rate(app: &mut PhotocraftApp) -> Option<DialogId> {
    let (rows, fields) = params_for(app, TIMELINE_FRAME_RATE)?;
    Some(open_form(app, TIMELINE_FRAME_RATE, "Timeline Frame Rate", rows, fields, Value::Null))
}

/// The rows, and the opening values that are not row defaults, of command `id`'s form. `None` when `id` has no form or
/// its precondition (a document, a layer) is missing; the engine command then reports it.
pub(super) fn params_for(app: &mut PhotocraftApp, id: &str) -> Option<(Vec<Param>, DialogFields)> {
    let doc = app.session.active().map(|d| (d.doc.size.width, d.doc.size.height, d.doc.name.clone()));
    let dir = crate::dialogs::file_forms::default_dir(app);
    let plain = |rows: Vec<Param>| Some((rows, DialogFields::new()));
    match id {
        "layer.videoLayers.interpretFootage" => {
            let st = app.session.active()?;
            let layer = st.active_layer?;
            let fps = st.doc.layer(layer).and_then(|l| l.video.as_ref()).map_or(30.0, |v| f64::from(v.fps));
            plain(vec![Param::new("fps", tl!("Frame Rate"), ParamKind::number(Some(0.01), Some(1000.0), fps, 1.0, 2)).not_remembered()])
        }
        TIMELINE_FRAME_RATE => {
            let timeline = app.session.active()?.doc.timeline.as_ref()?;
            // Stored as `f32`, so round to the three decimals the field edits (23.976, 29.97, 59.94 match cleanly).
            let fps = (f64::from(timeline.fps) * 1000.0).round() / 1000.0;
            let preset = timeline_fps_preset(fps);
            let preset_row = Param::custom(TIMELINE_FPS_PRESET, tl!("Frame Rate:"), |ui, fields, _| {
                let entries: Vec<Entry<String>> = TIMELINE_FRAME_RATE_PRESETS
                    .iter()
                    .map(|(id, _)| Entry::new((*id).to_owned(), *id))
                    .chain([Entry::separator(), Entry::new(TIMELINE_FPS_CUSTOM.to_owned(), tl!("Custom"))])
                    .collect();
                let selected = fields.text(TIMELINE_FPS_PRESET).unwrap_or(TIMELINE_FPS_CUSTOM).to_owned();
                let picked = Select::new(tl!("Frame Rate Preset"), Bind::given(selected), &entries).show(ui);
                if let Some(choice) = picked.events.committed().cloned() {
                    fields.set(TIMELINE_FPS_PRESET, FieldValue::Text(choice.clone()));
                    if let Some((_, rate)) = TIMELINE_FRAME_RATE_PRESETS.iter().find(|(id, _)| *id == choice) {
                        fields.set("fps", FieldValue::Number(*rate));
                        fields.set(TIMELINE_FPS_SEEN, FieldValue::Number(*rate));
                        fields.set(TIMELINE_FPS_STORED, FieldValue::Number(*rate));
                    }
                }
                picked.response().clone()
            })
            .on_set(set_timeline_fps_preset)
            .companions([TIMELINE_FPS_SEEN])
            .opens_with(FieldValue::Text(preset.to_owned()))
            .beside_next();
            let fps_row = Param::new("fps", tl!("Frame Rate"), ParamKind::number(Some(1.0), Some(5000.0), fps, 1.0, 3))
                .hide_caption()
                .unit_label(tl!("fps"))
                .alert_without_unit()
                .alert_decimals(0)
                .not_remembered();
            let mut fields = DialogFields::from_pairs([("fps", FieldValue::Number(fps))]);
            fields.set(TIMELINE_FPS_PRESET, FieldValue::Text(preset.to_owned()));
            fields.set(TIMELINE_FPS_SEEN, FieldValue::Number(fps));
            // The stored `f32` rate exactly: the field shows it rounded, and an unchanged OK must not send the rounding.
            fields.set(TIMELINE_FPS_STORED, FieldValue::Number(f64::from(timeline.fps)));
            Some((vec![preset_row, fps_row], fields))
        }
        "file.automate.fitImage" => {
            let (w, h, _) = doc?;
            // The values Fit Image last ran with, else the document's size (#13853). A stored value that isn't a
            // usable size is ignored. The engine keeps them in the preferences, so the rows opt out of the
            // dialog's own remembered values.
            let kept = app.session.prefs().dialogs.get(photocraft_engine::file_cmds::FIT_IMAGE).cloned().unwrap_or_default();
            let size = |key: &str| kept.get(key).and_then(Value::as_u64).filter(|v| (1..=300_000).contains(v)).and_then(|v| i64::try_from(v).ok());
            let enlarge = kept.get("dontEnlarge").and_then(Value::as_bool).unwrap_or(false);
            // The rows stand in a framed Constrain Within group, "pixels" after each size, as in the reference
            // application (#13851); OK and Cancel stand on the right (`open_form_label`).
            let pixels = || Label::from(tl!("pixels"));
            plain(vec![
                Param::framed(tl!("Constrain Within")),
                Param::new("width", tl!("Width"), ParamKind::int(Some(1), Some(300_000), size("width").unwrap_or(i64::from(w))))
                    .unit_label(pixels())
                    .not_remembered(),
                Param::new("height", tl!("Height"), ParamKind::int(Some(1), Some(300_000), size("height").unwrap_or(i64::from(h))))
                    .unit_label(pixels())
                    .not_remembered(),
                Param::new("dontEnlarge", tl!("Don't Enlarge"), ParamKind::bool(enlarge)).not_remembered(),
            ])
        }
        crate::dialogs::conditional_mode_change_dialog::COMMAND => plain(crate::dialogs::conditional_mode_change_dialog::rows(app)),
        "file.export.layersToFiles" => {
            let (_, _, name) = doc?;
            // An unsaved document starts with an empty Destination, as the reference does (#13969).
            let dir = if app.session.active().is_some_and(|d| d.path.is_some()) { dir } else { String::new() };
            plain(vec![
                folder("dir", tl!("Destination"), dir),
                Param::new("prefix", tl!("File Name Prefix"), ParamKind::text(stem(&name))),
                Param::new("visibleOnly", tl!("Visible Layers Only"), ParamKind::bool(true)),
                // File Type dropdown and its options sit inside a framed File Type group box (#15884).
                Param::framed(tl!("File Type")),
                // The frame title names the dropdown, so the row's caption is hidden; the label stays its accessible name.
                choice("format", tl!("File Type"), export_formats(), "png").hide_caption(),
                export_quality(),
                // Shown for every file type (#13973).
                Param::new("iccProfile", tl!("Include ICC Profile"), ParamKind::bool(true)),
                Param::new("trim", tl!("Trim Layers"), ParamKind::bool(false)),
                Param::section_end("__fileTypeEnd"),
                // The reference application's help line under the rows (#13971).
                Param::read_only_text("help", Label::Empty, Label::from(tl!("Please specify the format and location for saving each layer as a file.")))
                    .full_width(),
            ])
        }
        LAYER_COMPS_TO_FILES => {
            let (_, _, name) = doc?;
            let mut rows = vec![
                // The folder of the last successful run, as the other rows (#13954); one that is gone is dropped on open
                // ([`lend_default_destination`]). The prefix isn't kept: it is the document's name on each open.
                folder("dir", tl!("Destination"), comps_default_dir(app)).remember_text(),
                Param::new("prefix", tl!("File Name Prefix"), ParamKind::text(stem(&name))),
                // Right of the prefix field in the reference application, with the same label although it controls the
                // running index; ticked by default (#13941).
                Param::new("index", tl!("File Name Prefix:"), ParamKind::bool(true)),
                Param::new("selectedOnly", tl!("Selected Layer Comps Only"), ParamKind::bool(false)),
                // The reference application's list, PSD chosen when the dialog opens (#13947); scripts still default to png.
                choice("format", tl!("File Type:"), artboard_formats(), "psd"),
            ];
            // Include ICC Profile and the chosen type's options, each type with its own settings (#13949). Their Quality
            // rows are plain rows, so the dialog remembers them with the others (#13954).
            rows.extend(layer_comps_export_options::rows());
            // The reference application's help line under the rows; it doesn't change with the file type (#13951). The
            // section end keeps it out of the last type's options, which hide with that type.
            rows.push(Param::section_end("helpEnd"));
            rows.push(
                Param::read_only_text("help", Label::Empty, Label::from(tl!("Please specify the format and location for saving each layer comp as a file.")))
                    .full_width(),
            );
            plain(rows)
        }
        "file.export.artboardsToFiles" => {
            let (_, _, name) = doc?;
            let mut rows = vec![
                folder("dir", tl!("Destination"), dir),
                Param::new("prefix", tl!("File Name Prefix"), ParamKind::text(stem(&name))),
                // Include Overlapping Areas / Artboard Content Only, right below the prefix, with no caption (#13629).
                Param::new(
                    "content",
                    "",
                    ParamKind::radio(
                        opts(&[("overlapping", tl!("Include Overlapping Areas")), ("artboard", tl!("Artboard Content Only"))]),
                        Some("overlapping".to_owned()),
                    ),
                ),
                // Export Selected Artboards, below the overlap radios (#13632): as Artboards to PDF's, ticked when an
                // artboard is the active layer, else greyed, and set from the selection at every open.
                export_selected_artboards(selected_visible_artboards(app)),
                // Include Background in Export, ticked, the last control before the file type (#13631). Unticked, each board's
                // white fill is left out of PNG, TIFF and WebP files.
                Param::new("includeBackground", tl!("Include Background in Export"), ParamKind::bool(true)),
                // The reference application's list, PSD chosen when the dialog opens (#13635).
                choice("format", tl!("File Type"), artboard_formats(), "psd"),
            ];
            // Export Options and each file type's settings (#13636; the JPEG quality is one of them), then Include Artboard
            // Name and its Name Options (#13637). A section's body runs to the next section and hides with it, so both
            // checkboxes come before the Options section: after it, Include Artboard Name would show only with Export Options.
            let mut export = artboard_export_options::rows().into_iter();
            let mut name = artboard_name_options::rows(&crate::type_tool::families()).into_iter();
            rows.extend(export.next());
            rows.extend(name.next());
            rows.extend(export);
            rows.extend(name);
            plain(rows)
        }
        "file.export.artboardsToPdf" => {
            let (_, _, name) = doc?;
            plain(vec![
                folder("dir", tl!("Destination"), "").not_remembered(),
                Param::new("prefix", tl!("File Name Prefix"), ParamKind::text(stem(&name))).not_remembered(),
                export_selected_artboards(selected_artboards(app)),
                // Include Overlapping Areas / Artboard Content Only, below Export Selected Artboards, with no caption (#13646).
                Param::new(
                    "content",
                    "",
                    ParamKind::radio(
                        opts(&[("overlapping", tl!("Include Overlapping Areas")), ("artboard", tl!("Artboard Content Only"))]),
                        Some("overlapping".to_owned()),
                    ),
                ),
                // Ticked on first open (#13648).
                Param::new("includeBackground", tl!("Include Background in Export"), ParamKind::bool(true)),
                Param::new("encoding", tl!("Encoding"), ParamKind::radio(opts(&[("zip", tl!("ZIP")), ("jpeg", tl!("JPEG"))]), Some("jpeg".to_owned()))),
                // A slider beside a number field that keeps a fractional value such as 7.6 (#21338).
                Param::new("quality", tl!("Quality"), ParamKind::range(0.0, 12.0, 8.0, SliderScale::Linear)).decimals(1).enabled_when("encoding", "jpeg"),
                // Ticked on first open (#13653).
                Param::new("includeIcc", tl!("Include ICC Profile"), ParamKind::bool(true)),
                // The page mode, a radio pair with no caption, Multi-Page Document first and selected (#13649).
                Param::new(
                    "mode",
                    "",
                    ParamKind::radio(
                        opts(&[("multiPage", tl!("Multi-Page Document")), ("perArtboard", tl!("Document Per Artboard"))]),
                        Some("multiPage".to_owned()),
                    ),
                ),
                // Unticked on first open; the form remembers it as the last run left it (#13644).
                Param::new("reversePageOrder", tl!("Reverse Page Order"), ParamKind::bool(false)),
            ])
        }
        "file.export.dataSetsAsFiles" => {
            use craft::host::PickRequest;
            use craft::ui::patterns::form_dialogs::PathRow;

            doc?;
            let destination = Param::custom("dir", tl!("Destination"), |ui, fields, _| {
                let current = fields.text("dir").unwrap_or_default().to_owned();
                let shown = PathRow::new(tl!("Destination"), Bind::given(current)).button(tl!("Select Folder…")).pick(PickRequest::folder("dialog")).show(ui);
                if let Some(path) = shown.picked.or_else(|| shown.edit.value().cloned()) {
                    fields.set("dir", path);
                }
                shown.response
            })
            .opens_with("");
            let (rows, _) = plain(vec![
                destination,
                Param::new("naming", tl!("File Naming"), ParamKind::text("{name}")),
                choice("extension", tl!("File Extension"), opts(&[(".psd", ".psd"), (".PSD", ".PSD")]), ".psd"),
                // Compatibility (#13763): on Windows its box is ticked and greyed, as measured; Unix writes spaces as
                // hyphens. The defaults elsewhere were not measured, so there nothing is ticked and the names stay as
                // they were. The three reach the command as its `compatibility` object.
                compatibility_box(DATA_SETS_WINDOWS, tl!("Windows"), cfg!(windows)),
                compatibility_box(DATA_SETS_MACINTOSH, tl!("Mac OS"), false),
                compatibility_box(DATA_SETS_UNIX, tl!("Unix"), false),
            ])?;
            let fields = remembered_data_sets_fields(app, &rows);
            Some((rows, fields))
        }
        "layer.new.artboard" => {
            doc?;
            let st = app.session.active()?;
            let (name, w, h) = photocraft_engine::artboard_cmds::new_artboard_dialog_defaults(&st.doc);
            // The fields open inside the 4 to 32000 px they take (#25783).
            let (w, h) = (new_artboard_side(w), new_artboard_side(h));
            let ppi = f64::from(st.doc.resolution_dpi);
            let ppi = if ppi.is_finite() && ppi > 0.0 { ppi } else { 72.0 };
            let units = craft::ui::runtime::env::Env::of_root(app.ctx()).units();
            let mut fields = DialogFields::new();
            fields.set("name", FieldValue::Text(name));
            fields.set("preset", FieldValue::Text(String::new()));
            fields.set("width", FieldValue::Number(w));
            fields.set("height", FieldValue::Number(h));
            let params = vec![
                Param::new("name", tl!("Name"), ParamKind::text("")).select_on_focus().not_remembered(),
                crate::dialogs::filter_dialog::artboard_from_layers_preset::row(Label::from(tl!("Preset"))).not_remembered(),
                new_artboard_size_row(&units, "width", tl!("Width"), w, ppi),
                new_artboard_size_row(&units, "height", tl!("Height"), h, ppi),
                choice(
                    "background",
                    tl!("Background Contents"),
                    opts(&[("white", tl!("White")), ("black", tl!("Black")), ("transparent", tl!("Transparent"))]),
                    "white",
                )
                .not_remembered(),
            ];
            Some((params, fields))
        }
        "file.export.colorLookupTables" => {
            let (_, _, name) = doc?;
            let base = stem(&name);
            // A selected adjustment is a common use case, but existing no-selection exports
            // continue to bake the entire visible stack. The scope remains explicit in the UI.
            let selected_adjustments = app.session.active().is_some_and(|st| {
                let chosen = st.selected_layers();
                !chosen.is_empty()
                    && chosen.iter().all(|id| {
                        st.doc.layers.iter().any(|root| root.id == *id)
                            && st.doc.layer(*id).is_some_and(|layer| layer.visible && matches!(layer.content, photocraft_doc::LayerContent::Adjustment(_)))
                    })
            });
            let scope = if selected_adjustments { "selected" } else { "all" };
            let rows = vec![
                Param::new("path", tl!("File"), ParamKind::text(format!("{dir}/{base}.cube"))),
                // A number row, not a whole-number one: the reference truncates a typed 9.6 to 9 points
                // and says "A number between 7 and 256", so the row keeps the fraction for the command
                // to truncate and writes the bounds whole.
                Param::new("size", tl!("Grid Size"), ParamKind::number(Some(7.0), Some(256.0), 32.0, 1.0, 2)).alert_decimals(0),
                Param::new("title", tl!("Title"), ParamKind::text(base)),
                choice("scope", tl!("Scope"), opts(&[("all", tl!("All Visible Layers")), ("selected", tl!("Selected Adjustments"))]), scope),
            ];
            // The framework drops a remembered grid the row can no longer hold, so a form last used
            // at 3 or 5 (the row's minimum was 2 before #13749) would reopen at the 32 default: an
            // export many times larger than the one the user made. Pass the nearest end instead, as
            // #14649 does for the Opacity row that Fill and Stroke share.
            let mut fields = DialogFields::new();
            if remembered_grid(app, id).is_some_and(|points| points < 7.0) {
                fields.set("size", 7.0);
            }
            Some((rows, fields))
        }
        // Photography automation (photo_cmds / lens_cmds): a folder (or the open documents).
        "file.automate.photomerge" => plain(vec![
            folder("paths", tl!("Source Folder"), dir),
            Param::new("useOpenDocuments", tl!("Use Open Documents"), ParamKind::bool(false)),
            choice(
                "layout",
                tl!("Layout"),
                opts(&[
                    ("auto", tl!("Auto")),
                    ("perspective", tl!("Perspective")),
                    ("cylindrical", tl!("Cylindrical")),
                    ("spherical", tl!("Spherical")),
                    ("collage", tl!("Collage")),
                    ("reposition", tl!("Reposition")),
                ]),
                "auto",
            ),
            Param::new("blend", tl!("Blend Images Together"), ParamKind::bool(true)),
            Param::new("vignetteRemoval", tl!("Vignette Removal"), ParamKind::bool(false)),
            Param::new("geometricCorrection", tl!("Geometric Distortion Correction"), ParamKind::bool(false)),
            Param::new("contentAwareFill", tl!("Content-Aware Fill Transparent Areas"), ParamKind::bool(false)),
        ]),
        "file.automate.mergeToHdrPro" => plain(vec![
            folder("paths", tl!("Source Folder"), dir),
            Param::new("useOpenDocuments", tl!("Use Open Documents"), ParamKind::bool(false)),
            Param::new("align", tl!("Attempt to Automatically Align Source Images"), ParamKind::bool(true)),
            Param::new("removeGhosts", tl!("Remove Ghosts"), ParamKind::bool(false)),
            choice("mode", tl!("Mode"), opts(&[("32", tl!("32 Bit")), ("16", tl!("16 Bit")), ("8", tl!("8 Bit"))]), "16"),
            choice(
                "method",
                tl!("Method"),
                opts(&[
                    ("localAdaptation", tl!("Local Adaptation")),
                    ("equalizeHistogram", tl!("Equalize Histogram")),
                    ("exposureGamma", tl!("Exposure and Gamma")),
                    ("highlightCompression", tl!("Highlight Compression")),
                ]),
                "localAdaptation",
            )
            .enabled_when_in("mode", ["16", "8"]),
            Param::new("radius", tl!("Radius"), ParamKind::number(Some(1.0), Some(500.0), 6.0, 1.0, 0)),
            Param::new("strength", tl!("Strength"), ParamKind::number(Some(0.1), Some(4.0), 0.53, 0.01, 2)),
            Param::new("gamma", tl!("Gamma"), ParamKind::number(Some(0.01), Some(9.99), 1.0, 0.01, 2)),
            Param::new("exposure", tl!("Exposure"), ParamKind::number(Some(-5.0), Some(5.0), 0.0, 0.1, 2)),
            Param::new("detail", tl!("Detail"), ParamKind::number(Some(-100.0), Some(300.0), 30.0, 1.0, 0)),
            Param::new("shadow", tl!("Shadow"), ParamKind::number(Some(-100.0), Some(100.0), 0.0, 1.0, 0))
                .enabled_when_in("mode", ["16", "8"])
                .enabled_when("method", "localAdaptation"),
            Param::new("highlight", tl!("Highlight"), ParamKind::number(Some(-100.0), Some(100.0), 0.0, 1.0, 0))
                .enabled_when_in("mode", ["16", "8"])
                .enabled_when("method", "localAdaptation"),
            Param::new("vibrance", tl!("Vibrance"), ParamKind::number(Some(-100.0), Some(100.0), 0.0, 1.0, 0))
                .enabled_when_in("mode", ["16", "8"])
                .enabled_when("method", "localAdaptation"),
            Param::new("saturation", tl!("Saturation"), ParamKind::number(Some(-100.0), Some(100.0), 20.0, 1.0, 0)),
        ]),

        crate::dialogs::lens_batch_ui::COMMAND => plain(crate::dialogs::lens_batch_ui::rows(app)),
        "file.scripts.imageProcessor" => {
            let subfolders = Label::from(tl!("Include All sub-folders"));
            let mut rows = vec![
                image_processor_section("1", tl!("Select the images to process")),
                image_processor_source(subfolders.clone()),
                // The source group above draws and edits this field. Keep its typed default and
                // remembered value here, since hosted forms don't remember custom rows.
                Param::new("includeSubfolders", subfolders, ParamKind::bool(false)).shown(false),
                Param::new("openFirstImage", tl!("Open First Image to Apply Settings"), ParamKind::bool(false))
                    .enabled_when("source", "folder")
                    .tooltip(tl!("Choose settings in RAW Develop for the first RAW image and use them for this run.")),
                image_processor_section("2", tl!("Select location to save processed images")),
                folder("output", tl!("Output Folder"), format!("{dir}/processed")),
                image_processor_section("3", tl!("File Type")),
                // One section per format: the checkbox that enables it, then its own options and size.
                Param::new("jpeg/enabled", tl!("Save as JPEG"), ParamKind::bool(true)),
                Param::new("jpeg/quality", tl!("Quality"), ParamKind::number(Some(1.0), Some(12.0), 5.0, 1.0, 2)).enabled_when("jpeg/enabled", true),
                Param::new("jpeg/convertToSrgb", tl!("Convert Profile to sRGB"), ParamKind::bool(false)).enabled_when("jpeg/enabled", true),
                Param::new("jpeg/resize", tl!("Resize to Fit"), ParamKind::bool(false)).enabled_when("jpeg/enabled", true),
                Param::new("jpeg/width", tl!("W"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("jpeg/resize", true),
                Param::new("jpeg/height", tl!("H"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("jpeg/resize", true),
                Param::new("psd/enabled", tl!("Save as PSD"), ParamKind::bool(false)),
                Param::new("psd/maximizeCompatibility", tl!("Maximize Compatibility"), ParamKind::bool(true)).enabled_when("psd/enabled", true),
                Param::new("psd/resize", tl!("Resize to Fit"), ParamKind::bool(false)).enabled_when("psd/enabled", true),
                Param::new("psd/width", tl!("W"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("psd/resize", true),
                Param::new("psd/height", tl!("H"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("psd/resize", true),
                Param::new("tiff/enabled", tl!("Save as TIFF"), ParamKind::bool(false)),
                Param::new("tiff/lzw", tl!("LZW Compression"), ParamKind::bool(false)).enabled_when("tiff/enabled", true),
                Param::new("tiff/resize", tl!("Resize to Fit"), ParamKind::bool(false)).enabled_when("tiff/enabled", true),
                Param::new("tiff/width", tl!("W"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("tiff/resize", true),
                Param::new("tiff/height", tl!("H"), ParamKind::int(Some(1), Some(30_000), 1)).enabled_when("tiff/resize", true),
            ];
            rows.extend(image_processor_action_rows(app));
            Some((rows, DialogFields::from_pairs([("input", "")])))
        }
        "file.automate.batch" => batch_form(app, &dir, None),
        "select.saveSelection" | "select.loadSelection" | "image.applyImage" | "image.calculations" => channel_form(app, id),
        _ => None,
    }
}

/// `side` pixels of the New Artboard dialog's defaults, inside the 4 to 32000 px its Width and Height take (#25783).
fn new_artboard_side(side: i64) -> f64 {
    use photocraft_engine::artboard_cmds::{FROM_LAYERS_MAX, FROM_LAYERS_MIN};
    side.clamp(FROM_LAYERS_MIN, FROM_LAYERS_MAX) as f64
}

/// A number automation writes to New Artboard's `width` or `height` (`ui.dialog.set`), held to the whole pixels from 4
/// to 32000 before the hosted dialog checks it against the row's bounds, which would refuse it: 0 sets 4 and 99999 sets
/// 32000, as typed text does. Any other field or value (text, null, the unit) is returned as it is.
pub(crate) fn new_artboard_size_write(field: &str, value: Value) -> Value {
    if !matches!(field, "width" | "height") {
        return value;
    }
    match value.as_f64().filter(|size| size.is_finite()) {
        Some(size) if new_artboard_side(size.round() as i64) != size => json!(new_artboard_side(size.round() as i64)),
        _ => value,
    }
}

/// New Artboard's Width or Height row (#25783), as in the reference application: a px suffix; px, cm,
/// mm and in read at the document's `ppi`, pt and pica at the app's points per inch. Text that is no
/// size is refused and the field keeps its value. The row's bounds are 4 to 32000 px and it clamps
/// quietly: a size outside them is held to the nearest end with no range alert, and the stored value
/// is in range on every keystroke while the typed text stays until the field is left. A change rule
/// that rewrote the value instead would replace the text being typed (`1080` became 4080). The row
/// keeps the standard reading with the edit's start value, so `*2`, `/2` and `+10` apply to the
/// current size. [`whole_artboard_size`] holds arrow steps to the same sizes and
/// [`new_artboard_size_write`] holds automation writes to them, also without a word; only the engine
/// command called directly refuses a size of 0 or less.
fn new_artboard_size_row(units: &craft::ui::runtime::env::Units, key: &'static str, label: &'static str, default: f64, ppi: f64) -> Param {
    use craft::behavior::NumberCodec;
    use craft::ui::runtime::env::LengthUnits;
    use photocraft_engine::artboard_cmds::{FROM_LAYERS_MAX, FROM_LAYERS_MIN};
    let codec = NumberCodec::new(units.length_reader(LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, ppi)), 0);
    Param::new(key, label, ParamKind::number(Some(FROM_LAYERS_MIN as f64), Some(FROM_LAYERS_MAX as f64), default, 1.0, 0))
        .unit(UnitKind::Pixels)
        .codec(codec)
        .clamp_quietly()
        .on_change(whole_artboard_size)
        .not_remembered()
}

/// An artboard is a whole number of pixels from 4 to 32000, the range Artboard from Layers takes
/// (#14577): a size typed with a fraction (`120.6`) or in another unit (`2 cm` at 72 ppi is 56.69 px)
/// rounds to the nearest pixel, and one outside the range becomes its nearest end, as in the
/// reference (#25783).
fn whole_artboard_size(fields: &mut DialogFields) {
    for key in ["width", "height"] {
        if let Some(size) = fields.number(key).filter(|size| size.is_finite()) {
            let whole = new_artboard_side(size.round() as i64);
            if whole != size {
                fields.set(key, FieldValue::Number(whole));
            }
        }
    }
}

/// The number has its own square slot so its outline stays circular in every theme.
fn image_processor_section(number: &'static str, title: impl Into<Label>) -> Param {
    use craft::ui::contract::Sizing;
    use craft::ui::display::{Divider, Picture};
    use craft::ui::layout_components::Row;
    use craft::ui::list::ThumbAspect;
    use craft::ui::primitives::{HAlign, PaintShape, StrokePlace, StrokeWidth, TextRun};
    use craft::ui::sections::{HeaderStrength, TitleRow};
    use craft::ui::style::TypeRole;

    let title = title.into();
    Param::custom(format!("section:{number}"), Label::Empty, move |ui, _, _| {
        Stack::new()
            .sizing(Sizing::FillWidth)
            .show(ui, |ui, _| {
                if number != "1" {
                    Divider::horizontal().show(ui);
                }
                Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
                    Picture::painter(number, ThumbAspect::SQUARE, |cx, rect| {
                        cx.with_draw(|draw| {
                            let ring = PaintShape::Circle(rect.center(), rect.width().min(rect.height()) / 2.0);
                            let ink = draw.role(|colors| colors.text.normal);
                            draw.stroke_placed(&ring, StrokePlace::Inside, StrokeWidth::Thin, ink);
                            draw.text(rect, &TextRun::new(number).role(TypeRole::Caption).align(HAlign::Center).color(ink));
                        });
                    })
                    .checker(false)
                    // The label names the badge for a screen reader; as a tooltip it would only repeat the number.
                    .tooltip("")
                    .show(ui);
                    TitleRow::new(title.clone()).strength(HeaderStrength::Section).show(ui);
                });
            })
            .output
    })
    .full_width()
    .on_set(|_, _, _| Err("Section headings are read-only".into()))
}

/// Buttons join a surrounding radio group's arrow navigation. Keep the picker beside the
/// group in its own column, aligned with the last radio, so Tab can reach it independently.
fn image_processor_folder_picker(ui: &mut egui::Ui, fields: &DialogFields, folder: bool) {
    use craft::ui::contract::Sizing;
    use craft::ui::display::Elide;
    use craft::ui::layout_components::Row;

    Stack::new()
        .fill()
        .footer(|ui, _| {
            Row::new().fill_width().show(ui, |ui, _| {
                if clicked(&Button::new(tl!("Select Folder…")).enabled(folder).tooltip(tl!("Choose the folder containing source images")).show(ui)) {
                    image_processor_ui::request_source_folder(ui.ctx());
                }
                let path = fields
                    .text("input")
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| Label::from(tl!("No images have been selected")), |path| Label::from(path.to_owned()));
                Text::new(path).enabled(folder).elide(Elide::Middle).sizing(Sizing::FillWidth).show(ui);
            });
        })
        .show(ui, |_, _| {});
}

/// Keep the radios in one keyboard group even with the subfolder check between them.
fn image_processor_source(subfolders: Label) -> Param {
    use craft::ui::choice::{Radio, RadioGroup};
    use craft::ui::layout_components::Row;

    Param::custom("source", Label::Empty, move |ui, fields, cx| {
        let current = fields.text("source").unwrap_or("folder").to_owned();
        let folder = current == "folder";
        let has_open = image_processor_ui::has_open_documents(ui.ctx());
        Stack::new()
            .fill_width()
            .show(ui, |ui, _| {
                Row::new().fill_width().show(ui, |ui, _| {
                    let group = RadioGroup::new(tl!("Image source"), Bind::given(current.clone())).show(ui, |ui, _| {
                        Radio::new("open".to_owned()).label(tl!("Use Open Images")).enabled(has_open).show(ui);
                        let check = Checkbox::new(Bind::given(fields.bool("includeSubfolders").unwrap_or(false)))
                            .label(subfolders.clone())
                            .enabled(folder)
                            .tooltip(tl!("Also process images in nested source folders"));
                        let check = if let Some(key) = cx.part_key("includeSubfolders") { check.automation_key(key) } else { check };
                        let shown = check.show(ui);
                        cx.gesture(&shown.events);
                        if let Some(&on) = shown.value() {
                            fields.set("includeSubfolders", on);
                        }
                        Radio::new("folder".to_owned()).label(tl!("Use a folder")).show(ui);
                    });
                    if let Some(picked) = group.output.value() {
                        fields.set("source", FieldValue::Text(picked.clone()));
                    }
                    image_processor_folder_picker(ui, fields, folder);
                });
                if current == "current" {
                    Text::new(tl!("Using the current document from loaded settings.")).show(ui);
                }
            })
            .output
    })
    .full_width()
    .opens_with("folder")
    .companions(["includeSubfolders", "input"])
    .on_set(|fields, key, value| {
        match (key, value) {
            ("source", Value::String(source)) if matches!(source.as_str(), "current" | "open" | "folder") => fields.set(key, FieldValue::Text(source)),
            ("source", _) => return Err("source must be current, open or folder".into()),
            _ if fields.text("source") != Some("folder") => return Err(format!("{key} requires a folder source")),
            ("input", Value::String(path)) => fields.set(key, FieldValue::Text(path)),
            ("includeSubfolders", Value::Bool(on)) => fields.set(key, on),
            _ => return Err(format!("Invalid value for {key}")),
        }
        Ok(())
    })
}

/// The Run Action rows of the Image Processor: a checkbox, then the Actions panel's sets and actions in panel order.
/// Both dropdowns wait for the checkbox. `nest` keeps `set` and `action` only while it is ticked.
fn image_processor_action_rows(app: &PhotocraftApp) -> Vec<Param> {
    use photocraft_engine::actions_cmds::ActionsExt;
    let actions = app.session.actions().list.actions();
    // Each action name once and each set that holds an action once, in list order.
    let (mut names, mut sets): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for action in actions {
        if !names.contains(&action.name) {
            names.push(action.name.clone());
        }
        if let Some(set) = action.set.as_ref().filter(|set| !sets.contains(*set)) {
            sets.push(set.clone());
        }
    }
    let first = actions.first();
    let mut rows = vec![image_processor_section("4", tl!("Preferences")), Param::new("runAction", tl!("Run Action"), ParamKind::bool(false))];
    if !sets.is_empty() {
        // An action outside any set has no set to name: the empty choice sends none (`nest` drops it).
        let mut choices = named(&sets);
        let ungrouped = actions.iter().any(|action| action.set.is_none());
        if ungrouped {
            choices.insert(0, (String::new(), Label::from(tl!("No Set"))));
        }
        let default = first.map(|action| action.set.clone().unwrap_or_default()).or_else(|| sets.first().cloned());
        rows.push(Param::new("set", tl!("Set"), ParamKind::choice(choices, default)).enabled_when("runAction", true));
    }
    rows.push(Param::new("action", tl!("Action"), ParamKind::choice(named(&names), names.first().cloned())).enabled_when("runAction", true));
    rows
}

/// The Batch Source check boxes in the reference application's order: the key the command gets, and
/// the caption over it. Each key is one row's own key rather than a row of a kind the form fills in
/// with a default, so a box nobody ticked is no value at all and Source Opened Files can leave all of
/// them out: the engine refuses `overrideOpen`, `suppressOpenOptions` and `suppressWarnings` with an
/// open source, and the reference application shows none of the options there.
const BATCH_SOURCE_CHECKS: [(&str, &str); 4] = [
    ("overrideOpen", "Override Action \"Open\" Commands"),
    ("includeSubfolders", "Include All Subfolders"),
    ("suppressOpenOptions", "Suppress File Open Options Dialogs"),
    ("suppressWarnings", "Suppress Color Profile Warnings"),
];

/// The "Don't show again" entry of the Override Action "Open" Commands message, kept with the other
/// dialog preferences.
pub(crate) const BATCH_OVERRIDE_PREF: &str = "batch.overrideOpenMessage";

/// The Source entries that take no pick: Import, because the app has no import plug-in to run, and
/// Opened Files while no document is open.
fn source_disabled(app: &PhotocraftApp) -> Vec<&'static str> {
    let mut disabled = vec!["import"];
    if app.session.active().is_none() {
        disabled.push("open");
    }
    disabled
}

/// The folder the Source options row holds: its text, or the path `ui.set` wrote under the same key.
fn batch_folder(fields: &DialogFields) -> Option<String> {
    fields.text("input").filter(|text| !text.is_empty()).map(str::to_owned)
}

/// The folder as the label under Choose… shows it: with the separator the reference application puts
/// at the end of the path it names.
fn shown_folder(path: &str) -> String {
    if path.ends_with('/') || path.ends_with('\\') {
        return path.to_owned();
    }
    format!("{path}{}", std::path::MAIN_SEPARATOR)
}

/// The folder pick Choose… filed and has not answered yet.
#[derive(Clone, Copy, Default)]
struct BatchPick(Option<PickId>);

/// Where the Batch Source row keeps its pending pick between passes.
fn batch_pick_slot() -> egui::Id {
    egui::Id::unique("pc-batch-source-pick")
}

/// Takes the answer of a pick the row filed: the chosen folder becomes the row's folder. A pick that
/// has not been answered stays filed; a Cancelled one leaves the folder as it was.
fn settle_folder_pick(ui: &egui::Ui, host: &Host, fields: &mut DialogFields) {
    let slot = batch_pick_slot();
    let waiting = ui.ctx().data_mut(|data| std::mem::take(data.get_temp_mut_or_default::<BatchPick>(slot)));
    let Some(ticket) = waiting.0 else { return };
    match host.files().take_answer(ticket) {
        // Not answered yet: file it again for the next pass.
        None => drop(ui.ctx().data_mut(|data| data.insert_temp(slot, waiting))),
        Some(picked) => {
            if let Some(path) = picked.first_path() {
                fields.set("input", FieldValue::Text(path.to_string_lossy().into_owned()));
            }
        }
    }
}

/// Files the folder pick Choose… asks for, starting in the folder the row holds. One at a time: a
/// second press while the picker is open asks for nothing.
fn ask_for_batch_folder(ui: &egui::Ui, host: &Host, fields: &DialogFields) {
    let slot = batch_pick_slot();
    let waiting = ui.ctx().data_mut(|data| data.get_temp::<BatchPick>(slot));
    if waiting.is_some_and(|pick| pick.0.is_some()) {
        return;
    }
    let mut request = PickRequest::folder("batch").title(tl!("Choose a batch folder…"));
    if let Some(path) = batch_folder(fields) {
        request = request.directory(path);
    }
    let ticket = host.files().pick(request);
    ui.ctx().data_mut(|data| data.insert_temp(slot, BatchPick(Some(ticket))));
}

/// The Batch form's Source options, under its Source dropdown: a Choose… row (the button and, once a
/// folder is chosen, that folder as a label under it) and then one row per check box of the reference
/// application, in its order. Each row owns its key, so a box nobody ticked is no value at all; the
/// check boxes are rows only while Source is Folder, and the Choose… row sweeps the keys out when it
/// is not, which is what the reference application sends there: none of them.
fn batch_source_rows(app: &PhotocraftApp) -> Vec<Param> {
    let mut rows = vec![batch_folder_row(app)];
    rows.extend(BATCH_SOURCE_CHECKS.map(|(key, caption)| batch_check_row(key, caption)));
    rows
}

/// The folder the run reads and the four check boxes, by key: what a source other than Folder leaves
/// out of the form.
const BATCH_SOURCE_KEYS: [&str; 5] = ["input", "overrideOpen", "includeSubfolders", "suppressOpenOptions", "suppressWarnings"];

/// Draws one row's controls: `body` runs inside the framework's own container, so its widgets take
/// clicks like a row of their own.
fn source_row_body(ui: &mut egui::Ui, mut body: impl FnMut(&mut egui::Ui)) -> egui::Response {
    Stack::new().show(ui, |ui, _| body(ui)).output
}

/// The Batch form's Source folder row: Choose… asks the host's file service for the folder the run
/// reads, and the folder it answered shows as a label under the button. It is drawn whatever Source
/// says, and with anything but Folder it draws nothing and takes the Source options' keys out of the
/// form, since a hidden row keeps what it was given.
fn batch_folder_row(app: &PhotocraftApp) -> Param {
    let host = Arc::clone(app.framework.host());
    Param::custom("input", Label::Empty, move |ui, fields, _cx| {
        settle_folder_pick(ui, &host, fields);
        let folder = fields.text("source") == Some("folder");
        if !folder {
            for key in BATCH_SOURCE_KEYS {
                fields.remove(key);
            }
        }
        source_row_body(ui, |ui| {
            if !folder {
                return;
            }
            if clicked(&Button::new(Label::from(tl!("Choose…"))).id_salt("chooseFolder").show(ui)) {
                ask_for_batch_folder(ui, &host, fields);
            }
            if let Some(path) = batch_folder(fields) {
                Text::new(shown_folder(&path)).show(ui);
            }
        })
    })
    // No label column: the reference application puts these controls under the Source dropdown with
    // their own wording beside them.
    .full_width()
    // The row is drawn under every Source, only to take the Source options' keys out, so it cannot hide
    // itself the way the check-box rows do. It takes input while Folder is chosen and nowhere else: a
    // `ui.set` between the Source switch and OK would otherwise put `input` back with no draw to clear
    // it, and the form sends a folder it does not show.
    .enabled_when("source", "folder")
    // A custom row stores whatever it is given; the folder the run reads is a path.
    .on_set(|fields, key, value| {
        let Value::String(path) = value else { return Err(format!("{key} must be text")) };
        fields.set(key, FieldValue::Text(path));
        Ok(())
    })
}

/// One Batch Source check box: its own row and its own key, so a box nobody ticked is no value at all,
/// hidden with any Source but Folder. `key` names the row and its value; `caption` is the reference
/// application's wording. The box draws on its own, as a form draws its own check row: in a stack its
/// caption is measured as a label column and cut short.
fn batch_check_row(key: &'static str, caption: &'static str) -> Param {
    Param::custom(key, Label::Empty, move |ui, fields, _cx| {
        let mut on = fields.bool(key).unwrap_or(false);
        let check = Checkbox::new(Bind::bound(&mut on)).label(Label::from(tl!(caption))).id_salt(key).show(ui);
        if on != fields.bool(key).unwrap_or(false) {
            fields.set(key, FieldValue::Bool(on));
        }
        check.response
    })
    .full_width()
    .visible_when("source", "folder")
    // A custom row stores whatever it is given: a `ui.set` of anything but true or false is refused here,
    // as the check row it replaces refused it, and not only by the engine once OK sends it.
    .on_set(|fields, key, value| {
        let Value::Bool(on) = value else { return Err(format!("{key} must be true or false")) };
        fields.set(key, FieldValue::Bool(on));
        Ok(())
    })
}

/// A Choose… pick nobody will read is forgotten, the way the application's own Browse route forgets a
/// pick of a dialog that closed: the host does not hold a ticket nobody will read, and an answer that
/// arrives later cannot walk into a folder row. It goes with the form that filed it and with the Source
/// that shows the row: under another Source the row draws only to clear the keys, so an answer kept
/// waiting there would overwrite the folder the form was given on the way back.
fn forget_pick_without_its_row(app: &PhotocraftApp, ctx: &egui::Context) {
    let row_shown = app.framework.dialogs.open_dialogs().into_iter().any(|dialog| {
        dialog.key.as_deref() == Some("file.automate.batch")
            && dialog.fields.as_ref().and_then(|fields| fields.get("source")).and_then(Value::as_str) == Some("folder")
    });
    if row_shown {
        return;
    }
    let slot = batch_pick_slot();
    let waiting = ctx.data_mut(|data| std::mem::take(data.get_temp_mut_or_default::<BatchPick>(slot)));
    if let Some(ticket) = waiting.0 {
        app.framework.host().files().forget(ticket);
    }
}

/// What each open Batch form had for `overrideOpen`, kept under the open it belongs to: the message
/// answers a tick, not a value the form opened with. A command form keeps its dialog id across its
/// opens, so the open's own number is part of the key.
#[derive(Clone, Default)]
struct OverrideSeen(Vec<(DialogId, u64, bool)>);

/// Where the Batch Override observations wait between passes.
fn override_seen_slot() -> egui::Id {
    egui::Id::unique("pc-batch-override-seen")
}

/// The `overrideOpen` of a Batch form, as the host reports its fields.
fn override_ticked(fields: Option<&Value>) -> bool {
    fields.and_then(|fields| fields.get("overrideOpen")).and_then(Value::as_bool).unwrap_or(false)
}

/// Notes what a Batch form opens with. The control channel can write the Override box in the turn that
/// opened the form, before it has drawn once, and the message answers that tick: so the observation
/// starts at the open, from the values the form was given, and not at the first pass that reads it.
pub(crate) fn note_batch_open(app: &PhotocraftApp, id: DialogId) {
    let opened = app.framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id == id);
    let (Some(fields), Some(open)) = (opened.and_then(|dialog| dialog.fields), app.framework.dialogs.open_serial(id)) else { return };
    app.ctx().data_mut(|data| {
        let seen = data.get_temp_mut_or_default::<OverrideSeen>(override_seen_slot());
        seen.0.retain(|(seen_id, seen_open, _)| *seen_id != id || *seen_open != open);
        seen.0.push((id, open, override_ticked(Some(&fields))));
    });
}

/// The Batch form's pass (a `dialogs::TAKERS` row): ticking Override Action "Open" Commands shows the
/// reference application's message with OK and Don't show again; unticking it shows nothing. The
/// message is a child of the form whose box was ticked, so an OK aimed at that form waits for the
/// message and a Cancel of the form takes the message with it.
pub(crate) fn batch_source_take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    forget_pick_without_its_row(app, ctx);
    let open: Vec<(DialogId, u64, bool)> = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|dialog| dialog.key.as_deref() == Some("file.automate.batch"))
        .filter_map(|dialog| Some((dialog.id, app.framework.dialogs.open_serial(dialog.id)?, override_ticked(dialog.fields.as_ref()))))
        .collect();
    let fired = ctx.data_mut(|data| {
        let seen = data.get_temp_mut_or_default::<OverrideSeen>(override_seen_slot());
        // An open that has gone takes its observation with it, also when no Batch form is left: the id
        // comes back at the next open, and that open starts from its own opening value.
        seen.0.retain(|(id, open_at, _)| open.iter().any(|(open_id, open_at_of, _)| *open_id == *id && *open_at_of == *open_at));
        let mut fired: Option<DialogId> = None;
        for (id, open_at, ticked) in open {
            match seen.0.iter_mut().find(|(seen_id, seen_open, _)| *seen_id == id && *seen_open == open_at) {
                Some((_, _, seen_on)) if *seen_on != ticked => {
                    *seen_on = ticked;
                    if ticked && fired.is_none() {
                        fired = Some(id);
                    }
                }
                Some(_) => {}
                // A form whose open was not noted when it opened: what it holds now stands as its start.
                None => seen.0.push((id, open_at, ticked)),
            }
        }
        fired
    });
    if let Some(form) = fired {
        let message = tl!(
            "When this option is on, source files will be opened from the source folder only by open steps in the action. If there are no open steps, no files will be opened."
        );
        let _ = crate::dialogs::alerts::alert_once_in(app, message, BATCH_OVERRIDE_PREF, form);
    }
}

/// File › Automate › Batch…: the selected action and its set, and where the files come from and go.
///
/// A recorded step's editor passes its `recorded` values: it opens even with no action selected (the step names
/// its own), and carries the recorded keys that no row here owns through to confirmation.
fn batch_form(app: &PhotocraftApp, dir: &str, recorded: Option<&Value>) -> Option<(Vec<Param>, DialogFields)> {
    // The Set dropdown is always shown and the Action dropdown lists only the chosen set's actions (#13672); both
    // rows come from the Actions panel module, which keeps a recorded set or action that is not loaded selectable.
    let mut rows = crate::actions::set_and_action_rows(app, recorded)?;
    // Recorded settings the form has no row for (a Save and Close destination, the open and naming options of an
    // imported step) are kept as they were recorded.
    let unowned: Vec<String> = recorded
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(key, _)| key.as_str())
        .filter(|key| !key.starts_with("__") && !matches!(*key, "errorLog" | "stopOnError" | "includeNonImages"))
        .filter(|key| !BATCH_FORM_KEYS.contains(key))
        .map(str::to_owned)
        .collect();
    let remembered: Option<Value> = saved_value(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope("file.automate.batch")));
    let remembered_explicit = remembered.as_ref().and_then(|value| value.get(BATCH_FORMAT_EXPLICIT)).and_then(Value::as_bool);
    let stored_explicit = saved_value::<Option<bool>>(app.ctx(), &BATCH_FORMAT_EXPLICIT_MEMORY);
    let stored_format = saved_value::<Option<String>>(app.ctx(), &BATCH_FORMAT_VALUE_MEMORY).filter(|format| valid_batch_format(format));
    // Before File Type was a custom row, ParamDialog remembered its value under the generic form key.
    // Custom rows are not part of ParamDialog's remembered fields, so carry a valid old value into
    // the new row until a successful form run stores the dedicated typed value.
    let legacy_format = if stored_format.is_none() && recorded.is_none() {
        remembered.as_ref().and_then(|value| value.get("format")).and_then(Value::as_str).filter(|format| valid_batch_format(format)).map(str::to_owned)
    } else {
        None
    };
    let stored_format = stored_format.or(legacy_format);
    let explicit_format = recorded.is_some()
        || remembered_explicit == Some(true)
        || stored_explicit == Some(true)
        || (remembered_explicit.is_none()
            && stored_explicit.is_none()
            // Existing forms saved before this marker are preserved, including an intentional `same`.
            && remembered.as_ref().and_then(|value| value.get("format")).is_some());
    if recorded.is_none() {
        set_saved_value(app.ctx(), &BATCH_FORMAT_EXPLICIT_MEMORY, Some(explicit_format));
    }
    let mut fields = DialogFields::from_pairs([(BATCH_FORMAT_EXPLICIT, FieldValue::Bool(explicit_format))]);
    if recorded.is_none()
        && explicit_format
        && let Some(format) = stored_format
    {
        fields.set("format", FieldValue::Text(format));
    }
    if recorded.is_some() {
        fields.set(BATCH_RECORDED_FORMAT, FieldValue::Bool(true));
    }
    rows.extend([
        // The reference application's three sources, in its order: Import greyed while the app has no
        // import plug-in, Opened Files only while a document is open (#13668). Changing the source
        // takes the Source options with it where it is written, before OK can read them; the folder
        // row's own sweep catches the same keys on the way to the screen.
        choice("source", tl!("Source"), opts(&[("folder", tl!("Folder")), ("import", tl!("Import")), ("open", tl!("Opened Files"))]), "folder")
            .disabled_options(source_disabled(app))
            .resets(BATCH_SOURCE_KEYS),
    ]);
    // Choose… and the folder it answered, then the four Source check boxes: one row each, so the form
    // gives every control its own room and a Source of Opened Files leaves the whole group out.
    rows.extend(batch_source_rows(app));
    // Only the interactive form remembers its Output Folder: a recorded step's editor opens under the same
    // memory key and keeps the folder stored in the step.
    let output = folder("output", tl!("Output Folder"), format!("{dir}/batch"));
    let output = if recorded.is_none() { output.remember_text() } else { output };
    rows.extend([
        output,
        batch_format_row(batch_pdf_action_options(app, recorded.is_none())),
        Param::new("naming", tl!("File Naming"), ParamKind::text("")).hint("{name}").tooltip("{name} · {serial} · {date} (UTC)"),
        Param::new("startingSerial", tl!("Starting Serial Number"), ParamKind::int(Some(1), None, 1)),
        // Off sends no quality, which keeps the command's JPEG and lossless WebP defaults.
        Param::new("quality", tl!("Quality"), ParamKind::optional_number(0.0, 12.0, None, 8.0, 0)),
        batch_errors_row(&unowned),
    ]);
    // A row's change, by the user, automation or a host answer, drops the recorded value it could not hold.
    let rows = rows
        .into_iter()
        .map(|row| {
            let kept = batch_kept_key(&row.key);
            if BATCH_FORM_KEYS.contains(&row.key.as_str()) { row.resets([kept]) } else { row }
        })
        .collect();
    Some((rows, fields))
}

/// The Set row's "None": the step names an action outside any set, so no set is sent.
const NO_SET: &str = "";

/// The Batch form sends no `set` for its None choice (#20048).
pub(crate) fn batch_set_params(map: &mut serde_json::Map<String, Value>) {
    map.remove(BATCH_FORMAT_EXPLICIT);
    map.remove(BATCH_RECORDED_FORMAT);
    if map.get("set").and_then(Value::as_str) == Some(NO_SET) {
        map.remove("set");
    }
}

/// Resolve the Batch form against its final set, action, and source at submission time. The
/// Action row can update after the format row was last drawn, so this is the authoritative path.
pub(crate) fn batch_playback_params(app: &PhotocraftApp, fields: &DialogFields, map: &mut serde_json::Map<String, Value>) {
    if fields.bool(BATCH_RECORDED_FORMAT).unwrap_or(false) {
        return;
    }
    let set = fields.text("set").unwrap_or_default();
    let action_name = map.get("action").and_then(Value::as_str);
    let Some(action) = action_name
        .and_then(|name| app.session.actions().list.actions().iter().find(|action| action.name == name && action.set.as_deref().unwrap_or_default() == set))
    else {
        return;
    };
    let pdf_save = batch_action_pdf_save(action);
    let folder = fields.text("source").unwrap_or("folder") == "folder";
    if !fields.bool(BATCH_FORMAT_EXPLICIT).unwrap_or(true) {
        map.insert("format".into(), json!(if folder && pdf_save.is_some() { "pdf" } else { "same" }));
    }
    if folder && let Some(params) = pdf_save {
        map.insert("overrideSaveAs".into(), json!(true));
        for key in ["pdfSpotPlates", "pdfStandard", "pdfOutputProfile", "pdfBleedMm", "pdfConvert"] {
            if let Some(choice) = params.get(key) {
                map.insert(key.into(), choice.clone());
            }
        }
    }
}

/// Remember a user-selected Batch File Type only after an ordinary form command succeeds.
pub(crate) fn batch_format_confirmed(ctx: &egui::Context, fields: &DialogFields) {
    if !fields.bool(BATCH_RECORDED_FORMAT).unwrap_or(false) && fields.bool(BATCH_FORMAT_EXPLICIT) == Some(true) {
        set_saved_value(ctx, &BATCH_FORMAT_EXPLICIT_MEMORY, Some(true));
        if let Some(format) = fields.text("format") {
            set_saved_value(ctx, &BATCH_FORMAT_VALUE_MEMORY, Some(format.to_owned()));
        }
    }
}

/// The keys the Batch form's own rows hold.
const BATCH_FORM_KEYS: [&str; 13] = [
    "set",
    "action",
    "source",
    "input",
    "overrideOpen",
    "includeSubfolders",
    "suppressOpenOptions",
    "suppressWarnings",
    "output",
    "format",
    "naming",
    "startingSerial",
    "quality",
];

const BATCH_ERRORS: &str = "__batchErrors";
const BATCH_LOG_PICK: &str = "batch.errorLog";
const BATCH_RECORDED_ERRORS: &str = "__batchRecordedErrors";
const BATCH_FORMAT_EXPLICIT: &str = "__batchFormatExplicit";
const BATCH_RECORDED_FORMAT: &str = "__batchRecordedFormat";
const BATCH_FORMAT_EXPLICIT_MEMORY: SaveKey = SaveKey::new("photocraft.file.automate.batch.explicitFormat");
const BATCH_FORMAT_VALUE_MEMORY: SaveKey = SaveKey::new("photocraft.file.automate.batch.explicitFormatValue");

/// Whether an enabled action has exactly one direct Save As step with a PDF destination.
fn batch_action_pdf_save(action: &photocraft_engine::actions_cmds::Action) -> Option<&Value> {
    // A nested or conditional action can supply a second effective save point. The UI only
    // examines direct steps, so keep this inference conservative when composition is present.
    if action.enabled_steps().any(|(_, step)| {
        matches!(step.command.as_str(), "actions.play" | "actions.conditional" | "file.automate.batch" | "file.automate.createDroplet" | "file.scripts.browse")
    }) {
        return None;
    }
    let mut saves = action.enabled_steps().filter(|(_, step)| matches!(step.command.as_str(), "file.save" | "file.saveAs" | "file.saveACopy"));
    let (_, step) = saves.next()?;
    if saves.next().is_some() || step.command != "file.saveAs" {
        return None;
    }
    let extension = step
        .params
        .get("path")
        .and_then(Value::as_str)
        .and_then(|path| path.split(['/', '\\']).next_back())
        .and_then(|name| name.rsplit_once('.').map(|(_, extension)| extension))
        .or_else(|| step.params.get("extension").and_then(Value::as_str));
    extension.is_some_and(|extension| extension.eq_ignore_ascii_case("pdf")).then_some(&step.params)
}

fn batch_pdf_action_options(app: &PhotocraftApp, include: bool) -> HashMap<(String, String), Option<Value>> {
    if !include {
        return HashMap::new();
    }
    app.session
        .actions()
        .list
        .actions()
        .iter()
        .filter_map(|action| {
            let params = batch_action_pdf_save(action)?;
            Some(((action.set.clone().unwrap_or_default(), action.name.clone()), params.get("pdfSpotPlates").cloned()))
        })
        .collect()
}

/// The selected Action supplies a new default only while the user has not chosen a File Type.
fn batch_format_row(pdf_actions: HashMap<(String, String), Option<Value>>) -> Param {
    let entries = [
        Entry::new("same".to_owned(), tl!("Same as Source")),
        Entry::new("png".to_owned(), tl!("PNG")),
        Entry::new("jpg".to_owned(), tl!("JPEG")),
        Entry::new("psd".to_owned(), tl!("PSD")),
        Entry::new("tiff".to_owned(), tl!("TIFF")),
        Entry::new("webp".to_owned(), tl!("WebP")),
        Entry::new("pdf".to_owned(), tl!("PDF")),
    ];
    let label = tl!("File Type");
    Param::custom("format", label, move |ui, fields, _cx| {
        let key = (fields.text("set").unwrap_or_default().to_owned(), fields.text("action").unwrap_or_default().to_owned());
        let folder_source = fields.text("source").unwrap_or("folder") == "folder";
        let eligible = folder_source && pdf_actions.contains_key(&key);
        if !fields.bool(BATCH_FORMAT_EXPLICIT).unwrap_or(false) {
            let inferred = if eligible { "pdf" } else { "same" };
            if fields.text("format") != Some(inferred) {
                fields.set("format", FieldValue::Text(inferred.to_owned()));
            }
        }
        let selected = fields.text("format").unwrap_or("same").to_owned();
        let picked = Select::new(label, Bind::given(selected), &entries).show(ui);
        if let Some(value) = picked.events.committed().cloned() {
            fields.set("format", FieldValue::Text(value));
            fields.set(BATCH_FORMAT_EXPLICIT, FieldValue::Bool(true));
        }
        let response = picked.response().clone();
        if eligible && fields.text("format") == Some("pdf") {
            let option = pdf_actions.get(&key).and_then(|value| value.as_ref()).and_then(Value::as_bool);
            let text = match option {
                Some(true) => tl!("Uses the Action's PDF settings, with spot plates"),
                Some(false) => tl!("Uses the Action's PDF settings, without spot plates"),
                None => tl!("Uses the Action's recorded PDF save settings"),
            };
            response.on_hover_text(text)
        } else {
            response
        }
    })
    .companions([BATCH_FORMAT_EXPLICIT])
    .opens_with(FieldValue::Text("same".into()))
    .on_set(|fields, key, value| {
        let Value::String(format) = value else { return Err("format must be text".to_string()) };
        if !valid_batch_format(&format) {
            return Err(format!("unsupported Batch File Type `{format}`"));
        }
        fields.set(key, FieldValue::Text(format));
        fields.set(BATCH_FORMAT_EXPLICIT, FieldValue::Bool(true));
        Ok(())
    })
}

fn valid_batch_format(format: &str) -> bool {
    matches!(format, "same" | "png" | "jpg" | "psd" | "tiff" | "webp" | "pdf")
}

/// Recorded values a row of this form cannot hold (an action that is not loaded, an input list, a file type
/// the File Type row does not offer), each under `__batchKept/<row key>` until that row changes.
const BATCH_KEPT: &str = "__batchKept/";

fn batch_kept_key(key: &str) -> String {
    format!("{BATCH_KEPT}{key}")
}

/// `carried` are recorded keys with no row of their own: this row holds them, untouched, beside its own.
fn batch_errors_row(carried: &[String]) -> Param {
    use craft::ui::buttons::Button;
    use craft::ui::contract::{Entry, clicked};
    use craft::ui::display::{Elide, Text};
    use craft::ui::pickers::Select;
    Param::custom(BATCH_ERRORS, tl!("Errors"), |ui, fields, requests| {
        let entries = [Entry::new("stop", tl!("Stop for Errors")), Entry::new("log", tl!("Log Errors to File"))];
        ui.vertical(|ui| {
            let response = ui.horizontal(|ui| {
                let selected = if fields.text(BATCH_ERRORS) == Some("log") { "log" } else { "stop" };
                let picked = Select::new(tl!("Errors"), Bind::given(selected), &entries).show(ui);
                if let Some(value) = picked.value().copied() {
                    fields.set(BATCH_ERRORS, FieldValue::Text(value.into()));
                }
                let logging = fields.text(BATCH_ERRORS) == Some("log");
                if clicked(&Button::new(tl!("Save As…")).enabled(logging).show(ui)) {
                    requests.request_action(BATCH_LOG_PICK);
                }
                picked.response().clone()
            });
            if let Some(path) = fields.text("errorLog").filter(|path| !path.is_empty()) {
                Text::new(Label::from(path.to_owned())).elide(Elide::Middle).show(ui);
            }
            response.response
        })
        .response
    })
    .opens_with(FieldValue::Text("stop".into()))
    .companions(["errorLog", "stopOnError", "includeNonImages", BATCH_RECORDED_ERRORS])
    .companions(BATCH_FORM_KEYS.iter().map(|key| batch_kept_key(key)))
    .companions(carried.iter().cloned())
    .on_set(|fields, key, value| {
        if matches!(key, "stopOnError" | "includeNonImages") || key == BATCH_RECORDED_ERRORS {
            if !value.is_boolean() && !(key != BATCH_RECORDED_ERRORS && value.is_null()) {
                return Err(format!("{key} must be true or false"));
            }
            fields.set(key, FieldValue::Json(value.clone()));
            return Ok(());
        }
        if key.starts_with(BATCH_KEPT) {
            fields.set(key, FieldValue::Json(value));
            return Ok(());
        }
        if key == "errorLog" && value.is_null() {
            fields.set(key, FieldValue::Json(Value::Null));
            return Ok(());
        }
        if !matches!(key, "errorLog" | BATCH_ERRORS) {
            // A carried recorded key: the engine judges its value, as it does a recorded step's.
            fields.set(key, FieldValue::Json(value.clone()));
            return Ok(());
        }
        let value = value.as_str().ok_or_else(|| format!("{key} must be text"))?;
        if key == BATCH_ERRORS && !matches!(value, "stop" | "log") {
            return Err("Errors must be stop or log".into());
        }
        fields.set(key, FieldValue::Text(value.into()));
        Ok(())
    })
}

/// A custom row asks for an action; the hosted form's existing path handler owns the picker and answer.
pub(crate) fn batch_error_action(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, action: &str) {
    use craft::ui::dialog::StackDialog as _;
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use craft::ui::runtime::requests::{PathFilter, PathRequest};
    let logging = app
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .is_some_and(|dialog| dialog.key() == Some("file.automate.batch") && dialog.fields().text(BATCH_ERRORS) == Some("log"));
    if action == BATCH_LOG_PICK && logging {
        crate::dialogs::params::start_pick(app, ctx, id, PathRequest::save("errorLog", "Untitled.txt", [PathFilter::new(tl!("Log (*.TXT)"), &["txt"])]));
    }
}

/// Layer Comps to Files' recorded step has rows for the params it holds: the schema form would send every other option
/// at a made-up default, and can't read a Destination. It remembers nothing, so the dialog keeps its own settings.
pub(crate) fn layer_comps_recorded_editor(app: &mut PhotocraftApp, title: &str, values: &Value) -> DialogId {
    let step = values.as_object().cloned().unwrap_or_default();
    let (rows, fields) = layer_comps_export_options::recorded(&step);
    let title = crate::dialogs::filter_dialog::title_of(title);
    open_form_values(app, LAYER_COMPS_TO_FILES, fields, Value::Null, false, move |fields: &mut DialogFields| {
        ParamDialog::command(LAYER_COMPS_TO_FILES, title.clone(), rows.clone()).values(Bind::bound(fields))
    })
}

/// Batch's recorded step uses the same rows as its interactive form, not the engine schema; the recorded
/// settings that form has no row for ride along unchanged.
pub(crate) fn batch_recorded_editor(app: &mut PhotocraftApp, title: &str, values: &Value) -> Result<DialogId, String> {
    let dir = crate::dialogs::file_forms::default_dir(app);
    let (rows, fields) = batch_form(app, &dir, Some(values)).ok_or("No action is available for Batch.")?;
    Ok(open_form(app, "file.automate.batch", title, rows, fields, Value::Null))
}

/// Recorded editors keep the original policy, including omitted/default fields, until the
/// user changes Errors. This seed is never used for a fresh interactive Batch form.
pub(crate) fn batch_recorded_values(values: &mut Value) {
    let Some(values) = values.as_object_mut() else { return };
    let stop = values.get("stopOnError").and_then(Value::as_bool).unwrap_or(false);
    values.insert(BATCH_ERRORS.into(), json!(if stop { "stop" } else { "log" }));
    values.insert(BATCH_RECORDED_ERRORS.into(), json!(true));
    values.insert(BATCH_FORMAT_EXPLICIT.into(), json!(true));
    values.insert(BATCH_RECORDED_FORMAT.into(), json!(true));
}

/// A recorded value its row refused (`refused`, from filling the recorded editor) must not be replaced by the
/// row's default when the editor is confirmed with that row never changed: keep it until the row changes.
pub(crate) fn batch_keep_refused(app: &mut PhotocraftApp, dialog: DialogId, refused: Vec<(String, Value)>) {
    let ctx = app.ctx().clone();
    // A recorded null is no value: the row's own opening value (a set's None, #20048) stands for it.
    for (key, recorded) in refused.into_iter().filter(|(key, recorded)| BATCH_FORM_KEYS.contains(&key.as_str()) && !recorded.is_null()) {
        let _ = app.framework.dialogs.set_json_field(&ctx, dialog, &batch_kept_key(&key), recorded);
    }
}

/// Only the Batch form translates the Errors choice. Script defaults and recorded ATN policy stay engine-owned.
pub(crate) fn batch_error_params(map: &mut serde_json::Map<String, Value>) {
    // A kept value is still here only while its row was never changed: the recorded value stands.
    let kept: Vec<String> = map.keys().filter(|key| key.starts_with(BATCH_KEPT)).cloned().collect();
    for kept in kept {
        if let (Some(recorded), Some(key)) = (map.remove(&kept), kept.strip_prefix(BATCH_KEPT)) {
            map.insert(key.to_owned(), recorded);
        }
    }
    let logging = map.remove(BATCH_ERRORS).and_then(|value| value.as_str().map(|s| s == "log")).unwrap_or(false);
    let recorded = map.remove(BATCH_RECORDED_ERRORS).and_then(|value| value.as_bool()).unwrap_or(false);
    let originally_logging = map.get("stopOnError").and_then(Value::as_bool) != Some(true);
    if recorded && map.get("destination").and_then(Value::as_str) == Some("saveAndClose") {
        // Save and Close writes each source over itself: the form's default Output Folder would refuse it.
        map.remove("output");
    }
    if recorded && logging == originally_logging {
        // The choice is unchanged: preserve all three recorded logging fields exactly. A
        // changed log path stays changed; only a changed Errors choice selects the new policy.
        return;
    }
    map.insert("stopOnError".into(), json!(!logging));
    map.insert("includeNonImages".into(), json!(logging));
    if !logging {
        // Switching back to Stop must never write the stale log path or process non-images.
        map.remove("errorLog");
    }
}

/// The channel workflow forms (see channels_panel.rs for the channel references): Save and Load Selection, Apply
/// Image and Calculations.
fn channel_form(app: &PhotocraftApp, id: &str) -> Option<(Vec<Param>, DialogFields)> {
    let st = app.session.active()?;
    let d = &st.doc;
    let mode = d.pixel_format().mode;
    let mut chans: Vec<String> = vec![photocraft_engine::channel_cmds::composite_name(mode).to_string()];
    if mode.color_channels() > 1 {
        chans.extend(photocraft_engine::channel_cmds::color_names(mode).iter().map(|n| n.to_string()));
    }
    chans.extend(d.channels.iter().map(|c| c.name.clone()));
    // Opening values that are not row defaults.
    let mut opening = DialogFields::new();
    // The active layer's transparency, and its mask only when it has one.
    let layer = st.active_layer.and_then(|l| d.layer(l));
    let mut load = chans.clone();
    if layer.is_some() {
        load.push("transparency".into());
    }
    if layer.is_some_and(|l| l.mask.is_some()) {
        load.push("mask".into());
    }
    load.push("selection".into());
    let operation =
        || opts(&[("new", tl!("New")), ("replace", tl!("Replace")), ("add", tl!("Add")), ("subtract", tl!("Subtract")), ("intersect", tl!("Intersect"))]);
    let rows = match id {
        "select.saveSelection" => {
            // The destinations: the alpha channels in panel order, then New, which stays preselected (#31821).
            let (destinations, selectors) = save_selection_destinations(d);
            opening.set(DESTINATION_SELECTORS, FieldValue::Json(Value::Object(selectors)));
            vec![
                choice("channel", tl!("Channel"), destinations, "new"),
                Param::new("name", tl!("Name"), ParamKind::text("")).enabled_when("channel", "new").disabled_value(""),
                choice("operation", tl!("Operation"), operation(), "new"),
            ]
        }
        "select.loadSelection" => {
            // A group's transparency (not an artboard's) loads nothing as a selection (#17050), so Load Selection
            // doesn't offer it; Apply Image and Calculations keep it as a source.
            let group = layer.is_some_and(|l| l.is_group() && l.artboard().is_none());
            let mut load: Vec<String> = load.into_iter().filter(|c| !(group && c.eq_ignore_ascii_case("transparency"))).collect();
            let first = d.channels.iter().map(|c| &c.name).find(|name| load.contains(name)).cloned().unwrap_or_else(|| chans[0].clone());
            // While Quick Mask mode is on, its mask ends the list and is the one the dialog opens on (#30738). That
            // was measured with no entries of the active layer's own (no layer, or the Background without a mask);
            // with a normal or masked layer active the case is unmeasured, so the list and default stay as before.
            let offers_quick_mask = d.quick_mask.is_some() && layer.is_none_or(|l| d.is_background(l.id) && l.mask.is_none());
            let first = if offers_quick_mask {
                // A saved alpha channel the engine reads as the Quick Mask (`quickMask`, "Quick Mask", any case; refs.rs) already put
                // such a name in the list: list the Quick Mask once, last.
                load.retain(|c| !matches!(c.to_ascii_lowercase().as_str(), "quickmask" | "quick mask"));
                load.push("quickMask".into());
                "quickMask".to_owned()
            } else {
                first
            };
            // Only the Quick Mask's own entry reads "Quick Mask": an alpha channel saved as `quickMask` keeps its name
            // whenever that entry is not offered.
            let mut load_options = channels(&load);
            if offers_quick_mask && let Some((_, label)) = load_options.last_mut() {
                *label = Label::from(tl!("Quick Mask"));
            }
            vec![
                // Nothing is remembered: every opening starts on the first channel with Invert off and New
                // Selection, as in the reference application (#30739).
                choice("channel", tl!("Channel"), load_options, &first).not_remembered(),
                Param::new("invert", tl!("Invert"), ParamKind::bool(false)).not_remembered(),
                // Four radio buttons with the full names, as in the reference application (#30741); the values stay.
                Param::new(
                    "operation",
                    tl!("Operation"),
                    ParamKind::radio(
                        opts(&[
                            ("new", tl!("New Selection")),
                            ("add", tl!("Add to Selection")),
                            ("subtract", tl!("Subtract from Selection")),
                            ("intersect", tl!("Intersect with Selection")),
                        ]),
                        Some("new".to_owned()),
                    ),
                )
                .not_remembered(),
            ]
        }
        "image.applyImage" => {
            // The target's own Layer and Channel rows; another source document has its own pair (#14480).
            let (entries, layer) = apply_image_layer_entries(d);
            let layers: Vec<(String, Label)> = entries.iter().map(|(id, label, _)| (id.clone(), label.clone())).collect();
            let on_target = |row: Param| row.visible_when(SOURCE_IS_TARGET, true);
            let mut rows = apply_image_source_rows(app);
            rows.push(on_target(choice("sourceLayer", tl!("Layer"), layers, &layer)));
            // The Channel list follows the chosen source layer (#14484): the layer the dialog opens on keeps
            // `sourceChannel`, every other layer has a row of its own, and only the chosen layer's is shown.
            let alphas = apply_image_alpha_options(d);
            let shared = (apply_image_target_channels(&load, chans.len(), &alphas), chans[0].clone());
            for (id, _, source) in &entries {
                let (list, default) = apply_image_layer_channels(d, *source, &alphas, shared.clone());
                let (key, shown) = if *id == layer {
                    ("sourceChannel".to_string(), DEFAULT_CHANNEL_SHOWN.to_string())
                } else {
                    (target_channel_key(id), target_channel_shown_key(id))
                };
                rows.push(apply_image_source_channel_row(&key, list, &default, &alphas).visible_when(shown, true));
            }
            rows.extend(apply_image_other_source_rows(app));
            rows.extend([
                Param::new("sourceInvert", tl!("Invert"), ParamKind::bool(false)),
                Param::read_only_text("__target", tl!("Target"), d.name.clone()),
                apply_image_blending(),
                // A whole percent with "%" and an arrow that opens a 0-100 slider (#14488).
                Param::new("opacity", tl!("Opacity"), ParamKind::range(0.0, 100.0, 100.0, SliderScale::Linear))
                    .decimals(0)
                    .unit(UnitKind::Percent)
                    .popup_slider(),
                // Scale and Offset only affect Add and Subtract, so only those show them; hidden, OK sends 1 and 0
                // (`apply_image_additive_derive`).
                Param::new("scale", tl!("Scale"), ParamKind::number(Some(0.001), Some(2.0), 1.0, 0.1, 3)).visible_when_in("blending", ADDITIVE),
                Param::new("offset", tl!("Offset"), ParamKind::int(Some(-255), Some(255), 0)).visible_when_in("blending", ADDITIVE),
                apply_image_preserve_row(app),
            ]);
            rows.extend(apply_image_mask_rows(app, false));
            rows
        }
        "image.calculations" => {
            // The rows after the two source groups live with the dialog (#14526); this arm hands them the Blending row
            // (#14523) and the Mask group (#14528). `calculations_sources` puts the source groups in front (#14520).
            crate::dialogs::calculations_ui::rows(calculations_blending(), apply_image_mask_rows(app, true))
        }
        // `params_for` routes only the four ids above here, so this asks for a new arm instead of
        // letting a fifth channel command quietly take the Calculations rows.
        _ => return None,
    };
    if id == "image.calculations" {
        // Blending is remembered across documents, while the per-document values
        // pass through the source rows again to discard unavailable channels.
        let mut fields = app.ctx().data(|data| data.get_temp(calculations_memory(d.id))).unwrap_or_default();
        let sources = calculations_sources::Sources::new(app)?;
        sources.restore(&mut fields);
        let rows = sources.with_rows(&rows, &mut fields);
        Some((rows, fields))
    } else {
        Some((rows, opening))
    }
}

/// Where the confirmed Calculations values of a document are kept for this session (#14531).
fn calculations_memory(doc: photocraft_doc::DocId) -> egui::Id {
    egui::Id::unique("photocraft.image.calculations").with(doc.0)
}

/// Resolve the Layer Comps panel selection for this run. The engine omits this document-local
/// id from recorded actions so playback resolves the selection again.
pub(crate) fn add_selected_comp(app: &PhotocraftApp, command: &str, params: &mut Value) -> Result<(), String> {
    if command != "file.export.layerCompsToFiles" || params.get("selectedOnly").and_then(Value::as_bool) != Some(true) || params.get("comps").is_some() {
        return Ok(());
    }
    let Some(id) = crate::panels::comps_ui::target(app) else {
        return Err(tl!("No layer comp is selected or applied, so nothing was exported.").to_string());
    };
    params["_panelComp"] = json!(id);
    Ok(())
}

/// After a successful OK in Calculations opened on `doc`: keeps its values for the next opening on that document.
/// `captured` is what the dialog captured when it opened: it says which document each source index means.
pub(crate) fn calculations_confirmed(app: &PhotocraftApp, doc: photocraft_doc::DocId, captured: &Value, fields: &DialogFields) {
    let mut kept = fields.clone();
    // Blending is the dialog's own memory, and the Preview box (#14530) is not a value of the run.
    kept.remove("blending");
    kept.remove("preview");
    calculations_sources::keep(captured, &mut kept);
    // The Mask group is not carried over: its document is an index of the documents open now (#14528).
    let mask_keys: Vec<String> = kept.iter().map(|(key, _)| key.to_owned()).filter(|key| key.starts_with("__mask") || key.starts_with("mask")).collect();
    for key in mask_keys {
        kept.remove(&key);
    }
    app.ctx().data_mut(|d| d.insert_temp(calculations_memory(doc), kept));
}

/// Apply Image's Source (#14480): the index of one of [`apply_image_documents`], the target by default.
const SOURCE_DOCUMENT: &str = "__sourceDocument";
/// Shows the target's own Layer and Channel rows (`sourceLayer`, `sourceChannel`): the target is the chosen Source.
const SOURCE_IS_TARGET: &str = "__sourceIsTarget";

/// The Layer row of source document `index` when it is not the target.
fn source_layer_key(index: usize) -> String {
    format!("__sourceLayer/{index}")
}

/// The Channel row of source document `index` when it is not the target.
fn source_channel_key(index: usize) -> String {
    format!("__sourceChannel/{index}")
}

/// Shows the Layer and Channel rows of source document `index`.
fn source_shown_key(index: usize) -> String {
    format!("__sourceShown/{index}")
}

/// Apply Image's Source row (#14480): the documents of [`apply_image_documents`]. It opens on the Source document of
/// the last OK on this target while that document is still open and listed, otherwise on the target (#14487). The row
/// holds a place in the document list, which closing a document changes, so the dialog's own memory skips it and
/// [`apply_image_confirmed`] keeps the document itself.
fn apply_image_source_rows(app: &PhotocraftApp) -> Vec<Param> {
    let documents = apply_image_documents(app);
    let names: Vec<(String, Label)> = documents.iter().map(|(i, d)| (i.to_string(), Label::from(d.name.clone()))).collect();
    let target = app.session.active().map(|st| st.doc.id.0);
    let kept = app.ctx().data(|d| d.get_temp::<(u64, u64)>(apply_image_source_memory()));
    let source = kept.filter(|(on, _)| Some(*on) == target).and_then(|(_, source)| documents.iter().find(|(_, d)| d.id.0 == source)).map(|(i, _)| *i);
    let chosen = source.or_else(|| app.session.active_index()).map(|i| i.to_string()).unwrap_or_default();
    vec![choice(SOURCE_DOCUMENT, tl!("Source"), names, &chosen).not_remembered()]
}

/// Where the last OK in Apply Image keeps `(target, source document)` for this session (#14487).
fn apply_image_source_memory() -> egui::Id {
    egui::Id::unique("photocraft.image.applyImage.source")
}

/// Where the last OK in Apply Image keeps `(document, layer, channel)` of the Layer and Channel rows of each source
/// document other than the target for this session, by document rather than by its place in the list (#14487).
fn apply_image_source_rows_memory() -> egui::Id {
    egui::Id::unique("photocraft.image.applyImage.sourceRows")
}

/// After a successful OK in Apply Image opened on `target`: keeps the chosen Source document for the next opening on
/// that target, and the Layer and Channel rows of every other source document by document (#14487). The other rows
/// are the dialog's own memory.
pub(crate) fn apply_image_confirmed(app: &PhotocraftApp, target: photocraft_doc::DocId, fields: &DialogFields) {
    let documents = app.session.documents();
    let source = fields.text(SOURCE_DOCUMENT).and_then(|s| s.parse::<usize>().ok()).and_then(|i| documents.get(i)).map(|st| st.doc.id.0);
    let rows: Vec<(u64, String, String)> = fields
        .iter()
        .filter_map(|(k, _)| k.strip_prefix("__sourceLayer/").and_then(|i| i.parse::<usize>().ok()))
        .filter_map(|i| {
            let doc = documents.get(i)?.doc.id.0;
            Some((doc, fields.text(&source_layer_key(i))?.to_owned(), fields.text(&source_channel_key(i))?.to_owned()))
        })
        .collect();
    app.ctx().data_mut(|d| {
        if let Some(source) = source {
            d.insert_temp(apply_image_source_memory(), (target.0, source));
        } else {
            d.remove::<(u64, u64)>(apply_image_source_memory());
        }
        d.insert_temp(apply_image_source_rows_memory(), rows);
    });
    apply_image_mask_confirmed(app, fields);
}

/// The target's own Channel options: `load` (the Load Selection list: its first `chans` entries the composite, the
/// colours and the alphas, then transparency, mask and selection) with the alpha channels as
/// [`apply_image_alpha_options`], so an alpha named as a built-in channel keeps its own option.
fn apply_image_target_channels(load: &[String], chans: usize, alphas: &[(String, Label)]) -> Vec<(String, Label)> {
    let builtins = chans.saturating_sub(alphas.len());
    let mut list = channels(load.get(..builtins).unwrap_or_default());
    list.extend_from_slice(alphas);
    list.extend(channels(load.get(chans..).unwrap_or_default()));
    list
}

/// Mark the first alpha option by ID so an alpha named like a built-in still gets its own divider.
fn apply_image_source_channel_row(key: &str, list: Vec<(String, Label)>, default: &str, alphas: &[(String, Label)]) -> Param {
    let alpha_start = alphas.first().and_then(|(alpha, _)| list.iter().position(|(id, _)| id == alpha));
    let row = choice(key, tl!("Channel"), list, default);
    if let Some(index) = alpha_start { row.separated_at(index) } else { row }
}

/// The Layer and Channel rows of each source document other than the target (#14480): its Layer list (as the
/// target's) and its channels (the composite, the colour channels of a colour document, the alpha channels).
fn apply_image_other_source_rows(app: &PhotocraftApp) -> Vec<Param> {
    let target = app.session.active_index();
    let kept = app.ctx().data(|d| d.get_temp::<Vec<(u64, String, String)>>(apply_image_source_rows_memory())).unwrap_or_default();
    let mut rows = Vec::new();
    for (i, doc) in apply_image_documents(app).into_iter().filter(|(i, _)| Some(*i) != target) {
        let (layers, layer) = apply_image_layers(doc);
        let mode = doc.pixel_format().mode;
        let mut names = vec![photocraft_engine::channel_cmds::composite_name(mode).to_string()];
        if mode.color_channels() > 1 {
            names.extend(photocraft_engine::channel_cmds::color_names(mode).iter().map(|n| n.to_string()));
        }
        let composite = names.first().cloned().unwrap_or_default();
        let mut list = channels(&names);
        let alphas = apply_image_alpha_options(doc);
        list.extend_from_slice(&alphas);
        // The rows hold a place in the document list, which closing a document changes: the dialog's own memory skips
        // them, and the Layer and Channel of the last OK come back with their document (#14487).
        let (kept_layer, kept_channel) = kept.iter().find(|(id, _, _)| *id == doc.id.0).map_or((None, None), |(_, l, c)| (Some(l), Some(c)));
        let layer = kept_layer.filter(|l| layers.iter().any(|(id, _)| id == *l)).cloned().unwrap_or(layer);
        let channel = kept_channel.filter(|c| list.iter().any(|(id, _)| id == *c)).cloned().unwrap_or(composite);
        rows.push(choice(&source_layer_key(i), tl!("Layer"), layers, &layer).visible_when(source_shown_key(i), true).not_remembered());
        rows.push(apply_image_source_channel_row(&source_channel_key(i), list, &channel, &alphas).visible_when(source_shown_key(i), true).not_remembered());
    }
    rows
}

/// Brings the Source group's shell keys and the source parameter up to date: the target as Source shows its own
/// Layer and Channel rows, which send the flat `sourceLayer` / `sourceChannel` / `sourceInvert` as before; another
/// document shows its own pair and sends `source: {document, layer, channel, invert}`, which the command reads before
/// the flat keys.
fn apply_image_source_derive(fields: &mut DialogFields) {
    let chosen = fields.text(SOURCE_DOCUMENT).and_then(|s| s.parse::<usize>().ok());
    let others: Vec<usize> = fields.iter().filter_map(|(k, _)| k.strip_prefix("__sourceLayer/").and_then(|i| i.parse().ok())).collect();
    for &i in &others {
        fields.set(source_shown_key(i), chosen == Some(i));
    }
    fields.remove("source");
    let other = chosen.filter(|i| others.contains(i));
    fields.set(SOURCE_IS_TARGET, other.is_none());
    let invert = fields.bool("sourceInvert") == Some(true);
    // The target's Channel row of the chosen layer (#14484): the row of a layer other than the one the dialog opens on
    // has its own key; the chosen layer's is the only one shown.
    let chosen_layer = fields.text("sourceLayer").unwrap_or("merged").to_owned();
    let own: Vec<String> = fields.iter().filter_map(|(k, _)| k.strip_prefix("__sourceChannelOf/").map(str::to_owned)).collect();
    for layer in &own {
        fields.set(target_channel_shown_key(layer), other.is_none() && *layer == chosen_layer);
    }
    fields.set(DEFAULT_CHANNEL_SHOWN, other.is_none() && !own.contains(&chosen_layer));
    let Some(i) = other else {
        // The target's flat keys carry plain names; an alpha or layer the engine would read as something else by its
        // name goes as an explicit selector in `source`, which the command reads before them. A layer with a Channel
        // row of its own always goes there: the flat `sourceChannel` belongs to another layer's list.
        let layer = apply_image_layer_selector(&chosen_layer);
        let own_channel = fields.text(&target_channel_key(&chosen_layer)).map(str::to_owned);
        let channel = own_channel.as_deref().or_else(|| fields.text("sourceChannel")).map(apply_image_channel_selector);
        if own_channel.is_some() || !layer.is_string() || channel.as_ref().is_some_and(Value::is_object) {
            let mut source = json!({"layer": layer, "invert": invert});
            if let (Some(channel), Some(map)) = (channel, source.as_object_mut()) {
                map.insert("channel".into(), channel);
            }
            fields.set("source", FieldValue::Json(source));
        }
        return;
    };
    let (Some(layer), Some(channel)) =
        (fields.text(&source_layer_key(i)).map(apply_image_layer_selector), fields.text(&source_channel_key(i)).map(apply_image_channel_selector))
    else {
        return;
    };
    fields.set("source", FieldValue::Json(json!({"document": i, "layer": layer, "channel": channel, "invert": invert})));
}

#[cfg(test)]
#[path = "../../dialogs/apply_image_source_document_tests.rs"]
mod apply_image_source_document_tests;
#[cfg(test)]
#[path = "../../dialogs/calculations_source_document_tests.rs"]
mod calculations_source_document_tests;

#[cfg(test)]
#[path = "apply_image_channel_list_tests.rs"]
mod apply_image_channel_list_tests;
#[cfg(test)]
#[path = "../../load_selection_quick_mask_tests.rs"]
mod load_selection_quick_mask_tests;
#[cfg(test)]
#[path = "relink_error_tests.rs"]
mod relink_error_tests;

#[cfg(test)]
#[path = "apply_image_remember_tests.rs"]
mod apply_image_remember_tests;

/// Apply Image's Mask... checkbox (#14489): off by default; ticked, it shows the mask group below it.
const MASK_ON: &str = "__mask";
/// The mask group's Source: the index of one of [`apply_image_documents`].
const MASK_SOURCE: &str = "__maskSource";
/// The mask group's Invert.
const MASK_INVERT: &str = "__maskInvert";

/// The mask Layer row of the source document `index`: each candidate document has its own Layer and Channel rows,
/// as their lists are that document's, and only the chosen document's pair is shown.
fn mask_layer_key(index: usize) -> String {
    format!("__maskLayer/{index}")
}

/// The mask Channel row of the source document `index`.
fn mask_channel_key(index: usize) -> String {
    format!("__maskChannel/{index}")
}

/// The shell key that shows the Layer and Channel rows of document `index`: the mask ticked and that document chosen
/// (a row takes one `visible_when` condition).
fn mask_shown_key(index: usize) -> String {
    format!("__maskShown/{index}")
}

/// The open documents Apply Image can read from (#14480, #14489): those with the target's pixel size and bit depth,
/// whatever their colour mode, in the order they were opened, as `(index, document)`. The target is among them.
pub(crate) fn apply_image_documents(app: &PhotocraftApp) -> Vec<(usize, &photocraft_doc::Document)> {
    let Some(target) = app.session.active() else { return Vec::new() };
    let (size, depth) = (target.doc.size, target.doc.depth);
    let mut documents: Vec<(usize, &photocraft_doc::Document)> =
        app.session.documents().iter().enumerate().filter(|(_, st)| st.doc.size == size && st.doc.depth == depth).map(|(i, st)| (i, &*st.doc)).collect();
    // Document ids are handed out as documents open, so they keep the opening order when tabs are dragged.
    documents.sort_by_key(|(_, d)| d.id.0);
    documents
}

/// The option id prefix of a layer the engine would not read by its plain name: one named "merged" (the composite) or
/// with no name, and so that no plain name is mistaken for one, any name with this prefix. The rest of the id is the
/// name, sent as `{"name": …}` ([`apply_image_layer_selector`]).
const LAYER_NAMED: &str = "layer#";
/// The option id prefix of a layer below another of the same name, which the engine would read as that upper layer by
/// name. The rest of the id is the layer's id, sent as the number itself ([`apply_image_layer_selector`]).
const LAYER_ID: &str = "layer@";
/// The option id prefix of an alpha channel the engine would not read by its plain name: one named as a built-in
/// channel ("Red", "RGB", "selection"…), a later one of a repeated name, one named as a channel value the source and
/// mask paths read as no channel ([`NO_CHANNEL`]), or one with this prefix. The rest of the id is its index, sent as
/// `{"alpha": index}` ([`apply_image_channel_selector`]).
const ALPHA_AT: &str = "alpha#";
/// Channel values the engine reads as no channel: a mask channel "none" is no mask, and an empty channel is dropped
/// from a flat source or mask (the source then reads the composite, the mask is off).
const NO_CHANNEL: [&str; 2] = ["", "none"];

/// The option id of the layer `name`: the name itself, unless the engine would read it as something else or the
/// dialog as one of its prefixed ids.
fn apply_image_layer_option(name: &str) -> String {
    if name.is_empty() || name == "merged" || name.starts_with(LAYER_NAMED) || name.starts_with(LAYER_ID) {
        format!("{LAYER_NAMED}{name}")
    } else {
        name.to_owned()
    }
}

/// The layer selector an Apply Image Layer option sends: `{"name": …}` for a [`LAYER_NAMED`] id, the layer id as a
/// number for a [`LAYER_ID`] id, else the id.
fn apply_image_layer_selector(id: &str) -> Value {
    if let Some(layer) = id.strip_prefix(LAYER_ID).and_then(|n| n.parse::<u64>().ok()) {
        return json!(layer);
    }
    id.strip_prefix(LAYER_NAMED).map_or_else(|| json!(id), |name| json!({"name": name}))
}

/// The channel selector an Apply Image Channel option sends: `{"alpha": index}` for an [`ALPHA_AT`] id, else the id.
fn apply_image_channel_selector(id: &str) -> Value {
    id.strip_prefix(ALPHA_AT).and_then(|i| i.parse::<u64>().ok()).map_or_else(|| json!(id), |i| json!({"alpha": i}))
}

/// The hidden Save Selection field that maps a destination id to the command's `channel` selector, for each id that is
/// not itself that selector.
const DESTINATION_SELECTORS: &str = "__destinationSelectors";

/// Save Selection's destination options, the alpha channels and then New, with the [`DESTINATION_SELECTORS`] map.
///
/// A channel's id is its name, so a script sets it by name, and the name is what the command gets and an Action
/// records. A name the command would read as New or as a built-in channel goes as `{"name": …}`. An alpha named `new`
/// and a later one of a repeated name cannot have their name as id: theirs is [`ALPHA_AT`] and the index, lengthened
/// until no channel has that name. Only the later one of a repeated name needs its position, `{"alpha": index}`.
fn save_selection_destinations(doc: &photocraft_doc::Document) -> (Vec<(String, Label)>, serde_json::Map<String, Value>) {
    use photocraft_engine::channel_cmds::{ChanRef, parse_ref};
    let mut options = Vec::new();
    let mut selectors = serde_json::Map::new();
    for (i, channel) in doc.channels.iter().enumerate() {
        let name = channel.name.as_str();
        let first = doc.channels.iter().position(|c| c.name == name) == Some(i);
        let mut id = channel.name.clone();
        if !first || name == "new" {
            id = format!("{ALPHA_AT}{i}");
            while doc.channels.iter().any(|c| c.name == id) {
                id.push('#');
            }
        }
        if !first {
            selectors.insert(id.clone(), json!({"alpha": i}));
        } else if name == "new" || parse_ref(&json!(name), doc) != Some(ChanRef::Alpha(i)) {
            selectors.insert(id.clone(), json!({"name": name}));
        }
        options.push((id, Label::from(channel.name.clone())));
    }
    options.extend(channels(&["new".to_string()]));
    (options, selectors)
}

/// Save Selection's destination as the command takes it: the selector [`DESTINATION_SELECTORS`] holds for the chosen
/// id, else the id itself (New, or an alpha's plain name).
pub(crate) fn save_selection_params(map: &mut serde_json::Map<String, Value>) {
    let selectors = map.remove(DESTINATION_SELECTORS);
    if let Some(selector) = map.get("channel").and_then(Value::as_str).and_then(|id| selectors.as_ref()?.get(id)).cloned() {
        map.insert("channel".into(), selector);
    }
}

/// A selector as a dialog field: a plain id as text, an explicit selector as JSON.
fn selector_field(selector: Value) -> FieldValue {
    match selector {
        Value::String(id) => FieldValue::Text(id),
        other => FieldValue::Json(other),
    }
}

/// The alpha channel options of a source document, labelled by name: an alpha whose name the engine reads as itself
/// keeps it as its id, any other is [`ALPHA_AT`] and its index, so no option shares an id with a built-in channel or
/// another alpha.
fn apply_image_alpha_options(doc: &photocraft_doc::Document) -> Vec<(String, Label)> {
    use photocraft_engine::channel_cmds::{ChanRef, parse_ref};
    doc.channels
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let plain = !c.name.starts_with(ALPHA_AT) && !NO_CHANNEL.contains(&c.name.as_str()) && parse_ref(&json!(c.name), doc) == Some(ChanRef::Alpha(i));
            (if plain { c.name.clone() } else { format!("{ALPHA_AT}{i}") }, Label::from(c.name.clone()))
        })
        .collect()
}

/// The Layer list of a source document and its default: Merged, then its pixel layers top to bottom, Merged first; a
/// single-layer document lists only that layer. A layer keeps its own option beside Merged whatever its name
/// ([`apply_image_layer_option`]); the engine reads a name as the topmost layer of that name, so a layer below another
/// of its name is offered by its id ([`LAYER_ID`]).
fn apply_image_layers(doc: &photocraft_doc::Document) -> (Vec<(String, Label)>, String) {
    let (entries, default) = apply_image_layer_entries(doc);
    (entries.into_iter().map(|(id, label, _)| (id, label)).collect(), default)
}

/// A Layer option: its id, its label and the layer it reads (`None` for Merged).
type LayerEntry<'a> = (String, Label, Option<&'a photocraft_doc::Layer>);

/// [`apply_image_layers`] with the layer each option reads (`None` for Merged), for the options that depend on it.
fn apply_image_layer_entries(doc: &photocraft_doc::Document) -> (Vec<LayerEntry<'_>>, String) {
    let all = doc.walk();
    if let [(_, _, only)] = all.as_slice() {
        let id = apply_image_layer_option(&only.name);
        return (vec![(id.clone(), Label::from(only.name.clone()), Some(*only))], id);
    }
    let mut names: Vec<&str> = Vec::new();
    let mut layers = vec![("merged".to_string(), Label::from(tl!("Merged")), None)];
    for (_, _, l) in all.iter().rev() {
        if l.surface().is_none() {
            continue;
        }
        let id = if names.contains(&l.name.as_str()) { format!("{LAYER_ID}{}", l.id.0) } else { apply_image_layer_option(&l.name) };
        names.push(&l.name);
        layers.push((id, Label::from(l.name.clone()), Some(*l)));
    }
    (layers, "merged".to_string())
}

/// The Channel row of the target's layer `layer` when it is not the layer the dialog opens on (that one keeps
/// `sourceChannel`): each source layer has its own list (#14484), and only the chosen layer's row is shown.
fn target_channel_key(layer: &str) -> String {
    format!("__sourceChannelOf/{layer}")
}

/// Shows the Channel row of the target's layer `layer` ([`target_channel_key`]).
fn target_channel_shown_key(layer: &str) -> String {
    format!("__sourceChannelShown/{layer}")
}

/// Shows the `sourceChannel` row: the target is the Source and its layer is the one that row belongs to.
const DEFAULT_CHANNEL_SHOWN: &str = "__sourceChannelShown";

/// The Channel list of the target read through source layer `layer` (`None`: Merged) and the channel the row opens on.
/// RGB and Grayscale documents list the channels of that source: the composite, the colour channels, the layer's own
/// Layer Mask (only when it has one) and Transparency (a layer, not Merged), then the alpha channels. The cases the
/// issue marks *not measured* (other colour modes, Merged on a document without a Background, a layer inside a group)
/// keep `shared`, the list of today. A Grayscale source lists Gray alone.
fn apply_image_layer_channels(
    doc: &photocraft_doc::Document,
    layer: Option<&photocraft_doc::Layer>,
    alphas: &[(String, Label)],
    shared: (Vec<(String, Label)>, String),
) -> (Vec<(String, Label)>, String) {
    let mode = doc.pixel_format().mode;
    if !matches!(mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Grayscale) || (layer.is_none() && doc.background().is_none()) {
        return shared;
    }
    // A layer inside a group was not measured: it keeps the shared list.
    if layer.is_some_and(|l| !doc.layers.iter().any(|top| top.id == l.id)) {
        return shared;
    }
    let composite = photocraft_engine::channel_cmds::composite_name(mode);
    let colors = photocraft_engine::channel_cmds::color_names(mode);
    // A Grayscale source lists Gray alone: no layer mask, transparency or alpha channels.
    if colors.len() <= 1 {
        return (vec![(composite.to_string(), Label::from(tl!("Gray")))], composite.to_string());
    }
    let mut options: Vec<(String, Label)> = Vec::new();
    if colors.len() > 1 {
        options.push((composite.to_string(), Label::from(tl!("RGB"))));
        options.extend(colors.iter().map(|n| (n.to_string(), Label::from(tl!(*n)))));
    } else {
        options.push((composite.to_string(), Label::from(tl!("Gray"))));
    }
    if layer.is_some_and(|l| l.mask.is_some()) {
        options.push(("mask".to_string(), Label::from(tl!("Layer Mask"))));
    }
    // A Background has no transparency of its own (not measured: it reads like Merged).
    if layer.is_some_and(|l| doc.background().is_none_or(|bg| bg.id != l.id)) {
        options.push(("transparency".to_string(), Label::from(tl!("Transparency"))));
    }
    options.extend_from_slice(alphas);
    (options, shared.1)
}

/// The mask Channel list of a source document and its default (#14489): its composite, read as luminosity and so named
/// Gray, the colour channels of a colour document, then its alpha channels (and Selection while it has one). A colour
/// document starts at its first colour channel and separates the alpha channels with a rule. A one-channel document
/// starts at Gray.
fn apply_image_mask_channel_row(key: &str, doc: &photocraft_doc::Document, first_alpha: bool, kept: Option<&str>) -> Param {
    let mode = doc.pixel_format().mode;
    let colour = mode.color_channels() > 1;
    let composite = photocraft_engine::channel_cmds::composite_name(mode).to_string();
    let mut list = vec![(composite.clone(), Label::from(tl!("Gray")))];
    let mut default = composite;
    if colour {
        let colors = photocraft_engine::channel_cmds::color_names(mode);
        if let Some(first) = colors.first() {
            default = (*first).to_string();
        }
        list.extend(colors.iter().map(|n| (n.to_string(), Label::from(n.to_string()))));
    }
    let alpha_start = list.len();
    let alphas = apply_image_alpha_options(doc);
    let separate_alpha = colour && !alphas.is_empty();
    // Calculations starts its mask at the first alpha channel when the document has one (#14528).
    if first_alpha && let Some((id, _)) = alphas.first() {
        default = id.clone();
    }
    list.extend(alphas);
    if doc.selection.is_some() {
        list.extend(channels(&["selection".to_string()]));
    }
    if let Some(kept) = kept.filter(|c| list.iter().any(|(id, _)| id == c)) {
        default = kept.to_owned();
    }
    let row = choice(key, tl!("Channel"), list, &default);
    if separate_alpha { row.separated_at(alpha_start) } else { row }
}

/// What the last OK in Apply Image kept of its Mask group for this session (#23604), by document rather than by its
/// place in the list: the Source document, and `(document, layer, channel)` of each document's Layer and Channel rows.
#[derive(Clone, Default)]
struct MaskMemory {
    source: Option<u64>,
    rows: Vec<(u64, String, String)>,
}

/// Where [`apply_image_mask_confirmed`] keeps the [`MaskMemory`].
fn apply_image_mask_memory() -> egui::Id {
    egui::Id::unique("photocraft.image.applyImage.mask")
}

/// After a successful OK in Apply Image: keeps the Mask group's Source document and every document's mask Layer and
/// Channel rows by document (#23604). Mask and Invert stay with the dialog's own memory.
fn apply_image_mask_confirmed(app: &PhotocraftApp, fields: &DialogFields) {
    let documents = app.session.documents();
    let doc_at = |i: usize| documents.get(i).map(|st| st.doc.id.0);
    let source = fields.text(MASK_SOURCE).and_then(|s| s.parse::<usize>().ok()).and_then(doc_at);
    let rows = fields
        .iter()
        .filter_map(|(k, _)| k.strip_prefix("__maskLayer/").and_then(|i| i.parse::<usize>().ok()))
        .filter_map(|i| Some((doc_at(i)?, fields.text(&mask_layer_key(i))?.to_owned(), fields.text(&mask_channel_key(i))?.to_owned())))
        .collect();
    app.ctx().data_mut(|d| d.insert_temp(apply_image_mask_memory(), MaskMemory { source, rows }));
}

/// Apply Image's Mask... checkbox and the group it opens (#14489): Source (the documents of [`apply_image_documents`],
/// the first by default), then that document's Layer and Channel, and Invert.
///
/// Image ▸ Calculations has the same group (#14528): its Source starts at the active document and its Channel at the
/// first alpha channel (`calculations`).
fn apply_image_mask_rows(app: &PhotocraftApp, calculations: bool) -> Vec<Param> {
    let documents = apply_image_documents(app);
    let shown = |row: Param| row.visible_when(MASK_ON, true);
    let names: Vec<(String, Label)> = documents.iter().map(|(i, d)| (i.to_string(), Label::from(d.name.clone()))).collect();
    let active = app.session.active().map(|st| st.doc.id);
    let active_index = documents.iter().find(|(_, d)| Some(d.id) == active).map(|(i, _)| i.to_string());
    // Apply Image's Source and Layer and Channel rows hold places in the document list, which closing a document
    // changes: the dialog's own memory skips them, and the last OK's come back with their document (#23604).
    // Calculations carries none of them to the next opening.
    let kept = if calculations { MaskMemory::default() } else { app.ctx().data(|d| d.get_temp::<MaskMemory>(apply_image_mask_memory())).unwrap_or_default() };
    let kept_source = kept.source.and_then(|source| documents.iter().find(|(_, d)| d.id.0 == source)).map(|(i, _)| i.to_string());
    let first = kept_source.or_else(|| active_index.filter(|_| calculations)).or_else(|| names.first().map(|(id, _)| id.clone())).unwrap_or_default();
    let mut rows = vec![Param::new(MASK_ON, tl!("Mask…"), ParamKind::bool(false)), shown(choice(MASK_SOURCE, tl!("Source"), names, &first)).not_remembered()];
    for (i, doc) in documents {
        let (mut layers, mut layer) = apply_image_layers(doc);
        // Calculations' Layer defaults to Merged whatever the document: a single-layer document offers its one layer
        // beside it there (Apply Image's list is unchanged).
        if calculations && !layers.iter().any(|(id, _)| id == "merged") {
            layers.insert(0, ("merged".to_string(), Label::from(tl!("Merged"))));
            layer = "merged".to_string();
        }
        let (kept_layer, kept_channel) = kept.rows.iter().find(|(id, _, _)| *id == doc.id.0).map_or((None, None), |(_, l, c)| (Some(l), Some(c.as_str())));
        if let Some(kept) = kept_layer.filter(|l| layers.iter().any(|(id, _)| id == *l)) {
            layer = kept.clone();
        }
        rows.push(choice(&mask_layer_key(i), tl!("Layer"), layers, &layer).separated_at(1).visible_when(mask_shown_key(i), true).not_remembered());
        rows.push(apply_image_mask_channel_row(&mask_channel_key(i), doc, calculations, kept_channel).visible_when(mask_shown_key(i), true).not_remembered());
    }
    rows.push(shown(Param::new(MASK_INVERT, tl!("Invert"), ParamKind::bool(false))));
    rows
}

/// Brings the mask group's shell keys and the `mask*` parameters of `image.applyImage` up to date: the chosen
/// document's Layer and Channel rows are shown, and OK sends `maskDocument`, `maskLayer`, `maskChannel` and, only when
/// Invert is ticked, `maskInvert`. With Mask unticked it sends no mask at all. A layer or alpha the engine would read as
/// something else by its name goes as an explicit selector.
fn apply_image_mask_derive(fields: &mut DialogFields) {
    let on = fields.bool(MASK_ON) == Some(true);
    let source = fields.text(MASK_SOURCE).and_then(|s| s.parse::<usize>().ok());
    let documents: Vec<usize> = fields.iter().filter_map(|(k, _)| k.strip_prefix("__maskLayer/").and_then(|i| i.parse().ok())).collect();
    for i in documents {
        fields.set(mask_shown_key(i), on && source == Some(i));
    }
    for key in ["maskDocument", "maskLayer", "maskChannel", "maskInvert"] {
        fields.remove(key);
    }
    let Some(i) = source.filter(|_| on) else { return };
    let Some(channel) = fields.text(&mask_channel_key(i)).map(apply_image_channel_selector) else { return };
    let layer = apply_image_layer_selector(fields.text(&mask_layer_key(i)).unwrap_or("merged"));
    fields.set("maskDocument", FieldValue::Int(i64::try_from(i).unwrap_or(i64::MAX)));
    fields.set("maskLayer", selector_field(layer));
    fields.set("maskChannel", selector_field(channel));
    if fields.bool(MASK_INVERT) == Some(true) {
        fields.set("maskInvert", true);
    }
}

#[cfg(test)]
#[path = "../../dialogs/apply_image_mask_group_tests.rs"]
mod apply_image_mask_group_tests;

/// The blend modes that show the Scale and Offset rows of Apply Image (#14488) and Calculations (#14526).
const ADDITIVE: [&str; 2] = ["add", "subtract"];

/// Scale and Offset only take part in Add and Subtract: with any other blending they are hidden, and OK sends Scale 1
/// and Offset 0 (#14488, and Calculations' rows of #14526).
fn apply_image_additive_derive(fields: &mut DialogFields) {
    if fields.text("blending").is_some_and(|mode| !ADDITIVE.contains(&mode)) {
        fields.set("scale", FieldValue::Number(1.0));
        fields.set("offset", FieldValue::Int(0));
    }
}

/// Apply Image's Preserve Transparency row, greyed where the target has no transparency to keep (#14488): the
/// Background layer, and a single targeted channel (one colour channel or an alpha channel).
fn apply_image_preserve_row(app: &PhotocraftApp) -> Param {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let row = Param::new("preserveTransparency", tl!("Preserve Transparency"), ParamKind::bool(false));
    let Some(st) = app.session.active() else { return row };
    let background = st.active_layer.is_some_and(|id| st.doc.background().is_some_and(|bg| bg.id == id));
    let one_channel =
        photocraft_engine::color_channels::selected(&app.session).is_some_and(|c| c.len() == 1) || matches!(st.channel_view.target, ChannelTarget::Alpha(_));
    // A greyed row neither brings back the tick of the last OK nor sends one: with it on, a single colour channel
    // would still skip transparent pixels (#22205).
    if background || one_channel { row.disabled().not_remembered().disabled_value(false) } else { row }
}

#[cfg(test)]
#[path = "../../dialogs/apply_image_layout_tests.rs"]
mod apply_image_layout_tests;

/// The Channel options of one Image ▸ Calculations source (#14521), in the reference application's
/// order: the composite read as "Gray", the mode's colour channels, then the source layer's Layer
/// Mask and Transparency — Layer Mask only when that layer has one — and then the document's alpha
/// channels in channel order. The option ids stay the ids `image.calculations` reads, so the params
/// the form sends on OK are unchanged for every entry that stays. The reference application draws a
/// rule before the alpha channels; the hosted choice row builds its entries from `(id, label)` pairs
/// and takes no separators (only the blend row draws group lines, from the mode keys), so this list
/// carries that group as an order and the drawn rule waits on the framework.
///
/// `layer` is the source layer the dialog chose, or `None` for Merged, which offers neither Layer
/// Mask nor Transparency. `None` is returned for the colour modes the issue marks *not measured*
/// (CMYK, Lab, Indexed and the rest), and for a
/// Merged source on a document without a Background, which the issue marks *not measured* too
/// (`has_background`): whether that source lists Transparency is unknown, so its list and default
/// stay the shared ones of [`channel_form`]. A row starts at the source's first colour channel,
/// "Red" on an RGB document; a one-channel source starts at its composite.
fn calculations_channels(
    mode: photocraft_doc::ColorMode,
    layer: Option<&photocraft_doc::Layer>,
    has_background: bool,
    alphas: &[String],
) -> Option<(Vec<(String, Label)>, String)> {
    if !matches!(mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Grayscale) || (layer.is_none() && !has_background) {
        return None;
    }
    let composite = photocraft_engine::channel_cmds::composite_name(mode);
    let colors = photocraft_engine::channel_cmds::color_names(mode);
    // The composite is the Gray entry, and a one-channel mode has no colour rows of its own.
    let mut options: Vec<(String, Label)> = vec![(composite.to_string(), Label::from(tl!("Gray")))];
    if colors.len() > 1 {
        options.extend(colors.iter().map(|n| (n.to_string(), Label::from(tl!(*n)))));
    }
    if layer.is_some_and(|l| l.mask.is_some()) {
        options.push(("mask".to_string(), Label::from(tl!("Layer Mask"))));
    }
    if layer.is_some() {
        options.push(("transparency".to_string(), Label::from(tl!("Transparency"))));
    }
    options.extend(alphas.iter().map(|n| (n.clone(), Label::from(n.clone()))));
    // `color_names` returns at least one name for every mode, so `first` is never none.
    let first_color = colors.first().copied().unwrap_or(composite);
    Some((options, if colors.len() > 1 { first_color } else { composite }.to_string()))
}

/// Batch's OK with Source: Folder and no source folder chosen (#13669).
pub(crate) const NO_SOURCE_FOLDER: &str = "You must choose a source folder.";
/// Batch's OK with a folder destination and no destination folder chosen (#13669).
pub(crate) const NO_DESTINATION_FOLDER: &str = "You must choose a destination folder.";

/// Does a Batch folder field name a folder? No value and an empty or blank path count as nothing chosen.
fn batch_folder_chosen(path: Option<&str>) -> bool {
    path.is_some_and(|path| !path.trim().is_empty())
}

/// The first of the reference's OK checks the Batch dialog's values fail, in its order: the source folder, then the
/// destination folder. Only a folder source has either: Opened Files reads no folder, and without an output it leaves
/// the documents open.
fn batch_missing_choice(fields: &DialogFields) -> Option<&'static str> {
    if fields.text("source").is_some_and(|source| source != "folder") {
        return None;
    }
    if !batch_folder_chosen(fields.text("input")) {
        return Some(NO_SOURCE_FOLDER);
    }
    let folder_destination = fields.text("destination").is_none_or(|destination| destination == "folder");
    (folder_destination && !batch_folder_chosen(fields.text("output"))).then_some(NO_DESTINATION_FOLDER)
}

/// The `ParamFamily::check` of the Batch dialog (#13669): OK, from the button or a confirm through the control channel,
/// is refused while a folder source or its destination names no folder. As in the reference, a one-button alert
/// titled "Batch" shows the message; the dialog stays open with its values (the refusal also shows under its rows and
/// answers a control-channel confirm), and nothing runs.
pub(crate) fn batch_check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let message = match batch_missing_choice(&result.fields) {
        Some(NO_SOURCE_FOLDER) => tl!("You must choose a source folder."),
        Some(_) => tl!("You must choose a destination folder."),
        None => return Ok(()),
    };
    crate::dialogs::alerts::show(app, craft::ui::dialog::Alert::new(tl!("Batch"), message));
    Err(Label::from(message))
}

/// Layer Comps to Files' and Layers to Files' OK (#13953, #13969): an empty Destination or one that does not exist shows its alert and keeps the
/// dialog open with its values; nothing is written. The path is checked as typed, as the engine takes it; only the
/// whitespace-only check trims.
pub(crate) fn comps_destination_check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let dir = result.fields.text("dir").unwrap_or_default();
    let message = if dir.trim().is_empty() {
        tl!("Please specify destination.")
    } else if cfg!(not(target_arch = "wasm32")) && matches!(std::path::Path::new(&dir).try_exists(), Ok(false)) {
        tl!("Destination does not exist.")
    } else {
        return Ok(());
    };
    crate::dialogs::alerts::alert(app, message);
    Err(Label::from(message))
}

/// Only these settings survive the menu dialog closing. Source, destination and their shell keys never do.
const LENS_BATCH_KEPT: [&str; 9] =
    ["format", "matchBestProfile", "profilePath", "profileXml", "correctDistortion", "correctCA", "correctVignette", "autoScale", "edge"];

/// Keep values the current controls can display; web profile contents follow the chosen display path.
fn lens_batch_settings(app: &mut PhotocraftApp, fields: &DialogFields) -> DialogFields {
    let rows = params_for(app, crate::dialogs::lens_batch_ui::COMMAND).map(|(rows, _)| rows).unwrap_or_default();
    let mut kept = DialogFields::new();
    for key in LENS_BATCH_KEPT {
        let Some(value) = fields.get(key) else { continue };
        let fits = if matches!(key, "profilePath" | "profileXml") {
            fields.text(key).is_some_and(|text| text.len() <= photocraft_algo::lcp::MAX_BYTES)
        } else {
            rows.iter().any(|row| row.key == key && row.kind.fits(value))
        };
        if fits {
            kept.set(key, value.clone());
        }
    }
    kept
}

/// Called only after the command succeeds. Generic Actions editors have no menu opening marker.
pub(crate) fn lens_batch_confirmed(app: &mut PhotocraftApp, fields: &DialogFields) {
    let captured = crate::dialogs::params::captured(app, crate::dialogs::lens_batch_ui::COMMAND);
    if captured.get("lensBatchMenu").and_then(Value::as_bool) == Some(true) {
        let kept = lens_batch_settings(app, fields);
        app.ui.lens_batch_kept = kept;
    }
}

#[cfg(test)]
#[path = "../../dialogs/lens_batch_sticky_tests.rs"]
mod lens_batch_sticky_tests;

/// Artboards to PDF's Run (#13657): a Destination that does not exist shows the reference's alert and keeps the dialog
/// open with its values; nothing is written. An empty Destination is left to the engine's error, as before. As in the
/// engine, the folder checked is the native parent of a file written there (off Windows a trailing `\` is part of the
/// file names).
pub(crate) fn artboards_pdf_destination_check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let dir = result.fields.text("dir").unwrap_or_default();
    if dir.trim().is_empty() || cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    let file = photocraft_engine::file_cmds::join(dir, "page.pdf");
    let parent = std::path::Path::new(&file).parent().filter(|p| !p.as_os_str().is_empty());
    if !parent.is_some_and(|p| matches!(p.try_exists(), Ok(false))) {
        return Ok(());
    }
    let message = tl!("Destination does not exist.");
    crate::dialogs::alerts::alert(app, message);
    Err(Label::from(message))
}

/// File › Export › Data Sets as Files (#13767).
pub(crate) const DATA_SETS: &str = "file.export.dataSetsAsFiles";

/// The Data Sets as Files Compatibility checkboxes' field keys (#13763), in the dialog's order.
pub(crate) const DATA_SETS_WINDOWS: &str = "compatibilityWindows";
pub(crate) const DATA_SETS_MACINTOSH: &str = "compatibilityMacintosh";
pub(crate) const DATA_SETS_UNIX: &str = "compatibilityUnix";

/// Recalls the last completed export, accepting only fields the current form still offers.
fn remembered_data_sets_fields(app: &PhotocraftApp, rows: &[Param]) -> DialogFields {
    let remembered = app.session.prefs().dialogs.get(DATA_SETS).cloned().or_else(|| {
        // Older versions remembered only the extension and compatibility flags in the framework.
        let key = SaveKey::named(crate::dialogs::params::memory_scope(DATA_SETS));
        serde_json::to_value(saved_value::<Option<DialogFields>>(app.ctx(), &key)?).ok()
    });
    let mut fields = DialogFields::new();
    let Some(map) = remembered.as_ref().and_then(Value::as_object) else { return fields };
    for (key, value) in map {
        if key == "dir" && !value.as_str().is_some_and(|dir| !dir.trim().is_empty() && std::path::Path::new(dir).is_dir()) {
            continue;
        }
        // The single-set selector stores the name as a one-element array. A different document may no longer have it.
        if key == "dataSets"
            && !value.as_array().is_some_and(|names| {
                names.len() == 1
                    && names[0]
                        .as_str()
                        .is_some_and(|name| app.session.active().is_some_and(|st| st.doc.variables.data_sets.iter().any(|set| set.name == name)))
            })
        {
            continue;
        }
        let _ = set_param_field(rows, &mut fields, key, value.clone());
    }
    fields
}

/// One Compatibility checkbox; `fixed` is ticked and greyed (Windows' box on Windows).
fn compatibility_box(key: &str, label: &'static str, fixed: bool) -> Param {
    let param = Param::new(key, label, ParamKind::bool(fixed));
    if fixed { param.disabled_value(true).disabled() } else { param }
}

/// Moves the Compatibility checkboxes' fields into the command's `compatibility` object (#13763).
pub(crate) fn nest_data_sets_compatibility(map: &mut serde_json::Map<String, Value>) {
    let mut flags = serde_json::Map::new();
    for (key, flag) in [(DATA_SETS_WINDOWS, "windows"), (DATA_SETS_MACINTOSH, "macintosh"), (DATA_SETS_UNIX, "unix")] {
        if let Some(value) = map.remove(key) {
            flags.insert(flag.to_owned(), value);
        }
    }
    if !flags.is_empty() {
        map.insert("compatibility".to_owned(), Value::Object(flags));
    }
}

/// The Data Sets as Files form's OK: runs the export with `missingImage: "stop"`, so a data set
/// whose replacement image is missing asks whether to export the remaining sets.
pub(crate) fn data_sets_run(app: &mut PhotocraftApp, ctx: &egui::Context, mut result: ParamResult) {
    // A Record Again editor answers its recorded step instead of exporting, so its values are not an export's.
    // `confirm` takes the held editor state, so this is asked before `run_command`.
    let record_again = crate::actions::record_again::owns_dialog(app, result.id);
    let remembered = if record_again { Value::Null } else { serde_json::to_value(&result.fields).unwrap_or_default() };
    result.fields.set("missingImage", FieldValue::Text("stop".into()));
    let doc = app.session.active().map(|st| st.doc.id);
    let params = crate::dialogs::filter_dialog::command_params(DATA_SETS, &result.fields);
    let journal = app.session.journal.len();
    let outcome = crate::dialogs::filter_dialog::run_command(app, ctx, DATA_SETS, result);
    data_sets_ran(app, outcome, DataSetsRun { doc, params, remembered, skipped: Vec::new(), journal, resumed: None });
}

/// One run of the export, from the form or from Yes: what its end needs to go on. The document it ran on, its
/// parameters, the form's values to remember once it finishes, the sets skipped so far, where the journal stood when it started, and whether it resumed an export.
pub(crate) struct DataSetsRun {
    doc: Option<photocraft_doc::DocId>,
    params: Value,
    remembered: Value,
    skipped: Vec<String>,
    journal: usize,
    /// The set a run after Yes resumed at; `None` for the form's run.
    resumed: Option<usize>,
}

/// After a run was started: run in the background (the app's own runs), its reply is pending, so the run waits for the
/// job's end ([`data_sets_job_ended`]); run inline, it goes on at once.
fn data_sets_ran(app: &mut PhotocraftApp, outcome: Result<Value, String>, run: DataSetsRun) {
    if outcome.as_ref().is_ok_and(|reply| reply.get("pending") == Some(&Value::Bool(true)))
        && let Some(job) = app.jobs.last_started
    {
        app.jobs.data_sets.push((job, run));
        return;
    }
    keep_prompt_params_out_of_the_journal(app, run.journal, run.resumed);
    match outcome {
        Ok(reply) => data_sets_went_on(app, run.doc, run.params, run.remembered, run.skipped, &reply),
        Err(error) => crate::notices::error(app, error),
    }
}

/// The end of the export job a run waits on ([`data_sets_ran`]): its step, journaled as the job ended, leaves out the
/// question's parameters, and a set it stopped at asks Yes / No, as after an inline run. `false` for any other job, and
/// for a failed or cancelled export, which ends as any job does.
pub(crate) fn data_sets_job_ended(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    let Some(at) = app.jobs.data_sets.iter().position(|(job, _)| *job == e.id) else { return false };
    let (_, run) = app.jobs.data_sets.remove(at);
    // A failed or cancelled export journals no step, so there is nothing of its own to clean.
    let photocraft_engine::jobs::JobOutcome::Done(reply) = &e.outcome else { return false };
    keep_prompt_params_out_of_the_journal(app, run.journal, run.resumed);
    app.sync_views();
    app.ui.status.clone_from(&e.label);
    app.ui.status_error = false;
    data_sets_went_on(app, run.doc, run.params, run.remembered, run.skipped, reply);
    true
}

/// `missingImage` and `start` belong to the question this form asks, not to the export: a recorded step
/// that kept them would, on playback, stop at a missing image without an error and skip the sets after it,
/// or write from a position chosen for another document. The step the form ran loses `missingImage`
/// (a playback is the plain export, and a missing image is an error again); the resumed run after Yes
/// (`resumed`) is part of the same export, so its step is not recorded at all.
pub(crate) fn keep_prompt_params_out_of_the_journal(app: &mut PhotocraftApp, from: usize, resumed: Option<usize>) {
    // The run's own step: the newest export step since the run started that still carries the question's parameters
    // as this run sent them (`missingImage: "stop"`, and `start` at the set a resumed run went on from). A background
    // export journals its step as its job ends; Data Sets as Files runs one at a time across documents
    // (`Session::job_conflict`), so no other export journals between this run's start and its end, and an older
    // export's step before `from` is never touched.
    let own = |params: &Value| {
        params.get("missingImage") == Some(&json!("stop"))
            && match resumed {
                Some(at) => params.get("start") == Some(&json!(at)),
                None => params.get("start").is_none(),
            }
    };
    let journal = &mut app.session.journal;
    let Some(at) = journal.iter().enumerate().skip(from).rev().find(|(_, (id, params))| id == DATA_SETS && own(params)).map(|(at, _)| at) else {
        return;
    };
    if resumed.is_some() {
        journal.remove(at);
    } else if let Some(map) = journal[at].1.as_object_mut() {
        map.remove("missingImage");
    }
}

/// The question a missing replacement image asks: the document, its edit revision and its variables
/// and data sets as the export read them, the export's parameters, the set it stopped at and where
/// the batch resumes, and the sets skipped so far.
pub(crate) struct DataSetsMissingImage {
    pub(crate) doc: Option<photocraft_doc::DocId>,
    pub(crate) revision: u64,
    pub(crate) defs: Vec<photocraft_doc::VariableDef>,
    pub(crate) sets: Vec<photocraft_doc::DataSet>,
    pub(crate) params: Value,
    remembered: Value,
    pub(crate) name: String,
    pub(crate) resume: usize,
    pub(crate) skipped: Vec<String>,
}

/// After one run of the export: a set it stopped at asks Yes / No, unless it was the last set
/// (not measured: today's error stands). A finished export lists the sets skipped in the status bar.
fn data_sets_went_on(app: &mut PhotocraftApp, doc: Option<photocraft_doc::DocId>, params: Value, remembered: Value, skipped: Vec<String>, reply: &Value) {
    let Some(stopped) = reply.get("stopped").filter(|s| s.is_object()) else {
        if remembered.is_object() {
            app.session.edit_prefs(|prefs| {
                prefs.dialogs.insert(DATA_SETS.to_owned(), crate::dialogs::without_nulls(remembered));
            });
        }
        if !skipped.is_empty() {
            app.ui.status = crate::i18n::fmt(tl!("Data sets not exported (replacement file not found): {names}"), &[("names", &skipped.join(", "))]);
            app.ui.status_error = false;
        }
        return;
    };
    let name = stopped.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
    let index = stopped.get("index").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let remaining = stopped.get("remaining").and_then(Value::as_u64).unwrap_or(0);
    let (Some(index), true) = (index, remaining > 0) else {
        let mut error = stopped.get("error").and_then(Value::as_str).unwrap_or(photocraft_engine::DATA_SET_FILE_MISSING).to_owned();
        // Sets an earlier Yes left out stay listed next to the last set's error.
        if !skipped.is_empty() {
            error.push(' ');
            error.push_str(&crate::i18n::fmt(tl!("Data sets not exported (replacement file not found): {names}"), &[("names", &skipped.join(", "))]));
        }
        crate::notices::error(app, error);
        return;
    };
    let message = crate::i18n::fmt(tl!("“{name}” was not exported: its replacement file was not found. Export the remaining data sets?"), &[("name", &name)]);
    // The sets of the document the export ran on, as Yes compares them: a resumed run restores the document that was
    // active, which may be another one by now.
    let (revision, defs, sets) = app
        .session
        .documents()
        .iter()
        .find(|st| Some(st.doc.id) == doc)
        .map(|st| (edit_revision(st), st.doc.variables.defs.clone(), st.doc.variables.data_sets.clone()))
        .unwrap_or_default();
    let tag = DataSetsMissingImage { doc, revision, defs, sets, params, remembered, name, resume: index.saturating_add(1), skipped };
    let prompt = craft::ui::dialog::StandardPrompt::custom(message)
        .title(tl!("Data Sets as Files"))
        .icon(craft::behavior::IconId::new("info"))
        .button(craft::ui::dialog::PromptChoice::Proceed, tl!("Yes"))
        .button(craft::ui::dialog::PromptChoice::Cancel, tl!("No"))
        .tag(tag);
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Data Sets as Files stopped: another question is open"));
    }
}

/// A document's revision without its view-only changes (channel eyes, Layers panel isolation),
/// which leave the exported files as they are.
fn edit_revision(st: &photocraft_engine::DocState) -> u64 {
    st.revision.wrapping_sub(st.view_revision)
}

/// The `PROMPTS` entry of the missing-image question: Yes skips that set and exports the rest
/// (asking again at the next missing image), No stops with the files written so far.
pub(crate) fn data_sets_answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut craft::ui::dialog::PromptAnswer) -> bool {
    let Some(mut pending) = answer.take_tag::<DataSetsMissingImage>() else { return false };
    pending.skipped.push(pending.name.clone());
    if answer.choice != craft::ui::dialog::PromptChoice::Proceed {
        // Sets skipped by an earlier Yes stay listed next to the one it stopped at.
        app.ui.status = if pending.skipped.len() > 1 {
            crate::i18n::fmt(
                tl!("Data Sets as Files stopped at “{name}”. Data sets not exported (replacement file not found): {names}"),
                &[("name", &pending.name), ("names", &pending.skipped.join(", "))],
            )
        } else {
            crate::i18n::fmt(tl!("Data Sets as Files stopped at “{name}”"), &[("name", &pending.name)])
        };
        app.ui.status_error = false;
        return true;
    }
    // The batch resumes by position from the document as it is now: data sets edited while the
    // question was open would resume at another set, variables bound anew would write the rest from
    // other layers, and an edited or resized document would make the rest differ from the files
    // already written, so the export ends there instead.
    let unchanged = app
        .session
        .documents()
        .iter()
        .find(|st| Some(st.doc.id) == pending.doc)
        .is_some_and(|st| edit_revision(st) == pending.revision && st.doc.variables.defs == pending.defs && st.doc.variables.data_sets == pending.sets);
    if pending.doc.is_some() && !unchanged {
        crate::dialogs::alerts::report_error(app, tl!("Data Sets as Files stopped: the document changed while the question was open"));
        return true;
    }
    let mut params = pending.params.clone();
    if let Some(map) = params.as_object_mut() {
        map.insert("start".into(), json!(pending.resume));
        map.insert("missingImage".into(), json!("stop"));
    }
    let run = |app: &mut PhotocraftApp| app.run(DATA_SETS, params.clone());
    let journal = app.session.journal.len();
    let outcome = match pending.doc {
        Some(doc) => app.with_document(doc, run),
        None => run(app),
    };
    data_sets_ran(
        app,
        outcome,
        DataSetsRun {
            doc: pending.doc,
            params: pending.params,
            remembered: pending.remembered,
            skipped: pending.skipped,
            journal,
            resumed: Some(pending.resume),
        },
    );
    true
}

#[cfg(test)]
#[path = "batch_errors_dropdown_tests.rs"]
mod batch_errors_dropdown_tests;
#[cfg(test)]
#[path = "batch_ok_validation_tests.rs"]
mod batch_ok_validation_tests;

#[cfg(test)]
#[path = "layers_to_files_tests.rs"]
mod layers_to_files_tests;

#[cfg(test)]
#[path = "../../export_data_sets_remember_tests.rs"]
mod export_data_sets_remember_tests;

/// Handle menu commands that need a shell action or a parameter dialog before execution.
pub(super) fn front(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id == "file.closeAll" || id == "file.closeOthers" {
        // Keep the remaining document's view (views are index-aligned with documents).
        let keep = app.session.active_index().and_then(|i| app.ui.views.get(i).cloned());
        let r = app.run(id, params.clone());
        if r.is_ok() {
            app.ui.views = if id == "file.closeAll" { Vec::new() } else { keep.into_iter().collect() };
            app.ui.windows.clear();
            app.sync_views();
        }
        return Some(r);
    }
    if id == "type.pasteLoremIpsum" && no_params(params) {
        // While typing, replace the selected characters, or insert at the caret.
        if let Some(te) = app.ui.text_edit.clone() {
            let [start, end] = crate::type_tool::selected_range(app).unwrap_or([te.caret; 2]);
            let r = app.run(id, json!({"layer": te.layer, "at": start, "end": end, "coalesce": te.session}));
            if let (Ok(v), Some(te)) = (&r, app.ui.text_edit.as_mut())
                && let Some(c) = v.get("caret").and_then(Value::as_u64)
            {
                te.caret = c as usize;
                te.anchor = c as usize;
            }
            return Some(r);
        }
        return None;
    }
    // The form's own OK runs the command with every part chosen; only a lone `path` asks for the parts of that file.
    let path_only = params.as_object().is_some_and(|o| o.len() == 1 && o.contains_key("path"));
    if id == "file.openExrParts" && (no_params(params) || path_only) {
        return open_exr_parts_dialog(app, params);
    }
    // Export Contents naming its `layer` but no `path` asks for the file like the menu does, for that smart object; with
    // a `path` the engine writes it.
    let named_export = id == "layer.smartObjects.exportContents" && params.get("path").is_none_or(Value::is_null);
    if !no_params(params) && !named_export {
        return None;
    }
    if id == "file.export.layersToFiles"
        && let Some(st) = app.session.active()
        && photocraft_engine::file_cmds::layers_to_files_needs_more_layers(&st.doc)
    {
        let message = tl!("Layers to Files needs a document with multiple layers.");
        crate::dialogs::alerts::alert(app, message);
        return Some(Err(message.to_owned()));
    }
    let label = photocraft_engine::commands::find(id).map_or(id, |c| c.label);
    match id {
        "file.fileInfo" => Some(crate::file_info_ui::open(app).map(opened)),
        "file.openAs" => Some(app.open_as_dialog_file()),
        "file.openAsSmartObject" => Some(app.open_dialog_as_smart_object()),
        "file.saveACopy" => Some(save_a_copy(app)),
        "file.placeEmbedded" | "file.placeLinked" => {
            if let Some(why) = app.refuse_place() {
                return Some(Err(why));
            }
            if app.ui.transform.is_some() {
                return Some(Err("Commit or cancel the transform first".into()));
            }
            let doc = match app.active_doc_id() {
                Ok(doc) => doc,
                Err(e) => return Some(Err(e)),
            };
            let linked = id == "file.placeLinked";
            let (ctx, queue_ctx) = (ctx.clone(), ctx.clone());
            let place = move |app: &mut PhotocraftApp, name: String, bytes: Vec<u8>| {
                if app.ui.transform.is_some() {
                    return Err("Commit or cancel the transform first".into());
                }
                app.refocus(doc)?;
                let linked = linked.then(|| name.clone());
                let result = app.place_bytes(&name, bytes, linked)?;
                // In the background, Free Transform starts when the layer has landed.
                if result.get("frame").and_then(Value::as_u64).is_none() && !crate::jobs_ui::track_place(app, &name, &result) {
                    crate::transform_tool::begin_placed(app, &ctx)?;
                }
                Ok(result)
            };
            if linked {
                return Some(app.pick_file_bytes(place));
            }
            // Place Embedded takes several files (#14107) and names its picker (#14110); one file is placed as before.
            Some(app.pick_files_bytes(Some(tl!("Place Embedded").to_string()), move |app, files| {
                match <[crate::file_dialog::PickedFile; 1]>::try_from(files) {
                    Ok([file]) => {
                        let (name, bytes) = file.read()?;
                        place(app, name, bytes)
                    }
                    Err(files) => {
                        if app.ui.transform.is_some() {
                            return Err("Commit or cancel the transform first".into());
                        }
                        app.refocus(doc)?;
                        let count = files.len();
                        app.place_picked(&queue_ctx, doc, files);
                        Ok(json!({ "files": count }))
                    }
                }
            }))
        }
        "layer.smartObjects.replaceContents" => {
            // The engine's rule first, as the greyed item applies it: several selected smart objects open no picker.
            if let Some(why) = app.session.disabled_reason_with(id, params) {
                return Some(Err(why));
            }
            let st = app.session.active()?;
            let (doc, layer) = (st.doc.id, st.active_layer?);
            // The reference's picker is titled "Replace File" (#31775); the system keeps its own button label.
            let start = crate::file_dialog::last_used_dir(&app.ui.recent_files);
            Some(app.pick_file_bytes_titled(&[], start, Some(tl!("Replace File")), None, None, move |app, name, bytes| {
                app.with_document(doc, |app| {
                    // The desktop picker names the file by its full path; the contents and the layer names follow the file's own name.
                    let name = crate::file_open::display_name(&name);
                    let result = photocraft_engine::smart_cmds::replace_contents_bytes(&mut app.session, layer, &name, bytes).map_err(|e| e.to_string());
                    app.sync_views();
                    if let Ok(value) = &result {
                        crate::notices::io_result_warnings(app, value, tl!("Replaced Smart Object contents"));
                    }
                    result
                })
            }))
        }
        "layer.smartObjects.exportContents" => Some(export_contents(app, params)),
        "layer.smartObjects.relinkToFile" => {
            let st = app.session.active()?;
            let (doc, layer) = (st.doc.id, st.active_layer?);
            // A link needs a file on disk: the desktop picker answers its full path, the web
            // picker only a name and the bytes, which can't be linked to.
            Some(app.pick_file_bytes(move |app, path, _| {
                if !std::path::Path::new(&path).is_absolute() {
                    return Err(format!("{path}: Relink to File needs a file on disk"));
                }
                app.with_document(doc, |app| {
                    let value =
                        app.run("layer.smartObjects.relinkToFile", json!({"layer": layer.0, "path": path})).map_err(|e| app.relink_read_failed(&path, e))?;
                    crate::notices::io_result_warnings(app, &value, tl!("Relinked Smart Object"));
                    Ok(value)
                })
            }))
        }
        "layer.smartObjects.convertToLinked" => {
            let st = app.session.active()?;
            let (doc, layer) = (st.doc.id, st.active_layer?);
            let (name, bytes) = match photocraft_engine::smart_cmds::contents_of(&st.doc, layer) {
                Ok(c) => c,
                Err(e) => return Some(Err(e.to_string())),
            };
            let layer_name = st.doc.layer(layer).map(|l| l.name.clone()).unwrap_or_default();
            let (suggested, extension) = convert_to_linked_suggestion(&layer_name, &name, &bytes);
            Some(app.pick_save_embedded(&suggested, extension, move |app, path| {
                app.with_document(doc, |app| {
                    let value = app.run("layer.smartObjects.convertToLinked", json!({"layer": layer.0, "path": path}))?;
                    crate::notices::io_result_warnings(app, &value, tl!("Converted to a linked Smart Object"));
                    Ok(value)
                })
            }))
        }
        "layer.videoLayers.newVideoLayerFromFile" => {
            let doc = match app.active_doc_id() {
                Ok(doc) => doc,
                Err(e) => return Some(Err(e)),
            };
            let cmd = id.to_string();
            Some(app.pick_new_video_layer(move |app, file| {
                let (PickedFile::Path(path) | PickedFile::Contents(path, _)) = file;
                // Before the switch to `doc`, which ends a Pen path being drawn in another tab.
                check_footage_file(&path).map_err(|e| app.footage_read_failed(&path, &e))?;
                if (app.ui.text_edit.is_some() || app.ui.pen.is_some())
                    && let Some(target) = app.session.documents().iter().find(|st| st.doc.id == doc)
                {
                    let checked = photocraft_engine::video_cmds::check_picked_series(&app.session, &path, target.doc.pixel_format());
                    checked.map_err(|e| app.footage_read_failed(&path, &e))?;
                }
                app.with_document(doc, |app| {
                    let r = app.run_typed(&cmd, json!({"path": path}));
                    footage_imported(app, &path, r.as_ref().ok(), false);
                    r.map_err(|e| app.footage_read_failed(&path, &e))
                })
            }))
        }
        "layer.videoLayers.replaceFootage" => {
            let doc = match app.active_doc_id() {
                Ok(doc) => doc,
                Err(e) => return Some(Err(e)),
            };
            let cmd = id.to_string();
            Some(app.pick_footage(move |app, file| {
                let path = match file {
                    crate::file_dialog::PickedFile::Path(path) => {
                        check_footage_file(&path).map_err(|e| app.footage_read_failed(&path, &e))?;
                        path
                    }
                    crate::file_dialog::PickedFile::Contents(name, _) => name,
                };
                app.with_document(doc, |app| {
                    let r = app.run(&cmd, json!({"path": path}));
                    footage_imported(app, &path, r.as_ref().ok(), true);
                    r
                })
            }))
        }
        "view.newGuideLayout" => Some(crate::guide_layout_ui::open(app).map(opened).ok_or_else(|| "no document".into())),
        "type.warpText" => Some(crate::dialogs::warp_text_faux_bold_prompt::open(app, label).map(opened)),
        "file.scripts.loadFilesIntoStack" => Some(Ok(json!({"dialog": crate::stack_dialog::open(app).value().to_string()}))),
        // Merge to HDR Pro starts with its source dialog; its OK opens the settings form (#14010). The web build keeps
        // the settings form: its picker answers with file contents, which the source list (paths) cannot hold.
        crate::dialogs::hdr_sources_dialog::COMMAND if !cfg!(target_arch = "wasm32") => Some(Ok(opened(crate::dialogs::hdr_sources_dialog::open(app)))),
        "file.export.dataSetsAsFiles" if cfg!(target_arch = "wasm32") => Some(Err(tl!("Data Sets as Files is unavailable on the web").to_string())),
        "file.automate.batch" if crate::actions::selected_action(app).is_none() => Some(Err("record an action in the Actions panel first".into())),
        // The document's checks come first: a refused document shows only the message (#13743).
        "file.export.colorLookupTables" if color_lookup_refusal(app).is_some() => color_lookup_refusal(app).map(Err),
        _ if is_form(id) => {
            let (rows, fields) = params_for(app, id)?;
            if id == "file.fileInfo" {
                let doc = app.session.active()?.doc.id;
                let title = Label::from(crate::dialogs::file_info_title(app));
                Some(Ok(opened(open_form_label(app, id, title, rows, fields, json!({"document": doc.0})))))
            } else {
                let kept = (id == LAYER_COMPS_TO_FILES).then(|| lend_default_destination(app)).flatten();
                let dialog = open_form(app, id, label, rows, fields, Value::Null);
                if let Some(kept) = kept {
                    restore_remembered(app, kept);
                }
                // The Batch message answers a tick made after the form opened, and a control client writes
                // that tick before the form has drawn: what the form opens with is noted at the open.
                if id == "file.automate.batch" {
                    note_batch_open(app, dialog);
                }
                Some(Ok(opened(dialog)))
            }
        }
        _ => None,
    }
}

/// Why Color Lookup Tables refuses the active document, if it does (#13743).
fn color_lookup_refusal(app: &PhotocraftApp) -> Option<String> {
    app.session.active().and_then(|st| photocraft_engine::file_cmds::color_lookup_check(&st.doc).err())
}

/// Merge to HDR Pro's settings form over the sources its source dialog chose (#14010): the command's form with
/// `paths`, `align` and Manually Set EV's `exposures` (#14013) held in hidden rows. `None` when the command has no form.
pub(crate) fn open_merge_hdr_settings(app: &mut PhotocraftApp, paths: &[String], align: bool, exposures: Option<&[f64]>) -> Option<DialogId> {
    let id = crate::dialogs::hdr_sources_dialog::COMMAND;
    let (rows, fields) = params_for(app, id)?;
    let rows = crate::dialogs::hdr_sources_dialog::with_sources(rows, paths, align, exposures);
    Some(open_form(app, id, "Merge to HDR Pro…", rows, fields, Value::Null))
}

/// The name Save a Copy suggests: "<name> copy.psd" for a document with a file, or with
/// Preferences › File Handling › Do not append "copy" to filename (`copy_suffix` empty) the
/// document's own name (only the extension may change), as in Photoshop (#8080). A document that
/// was never saved suggests its own name without " copy" either way (#14169). The extension is
/// upper case with Preferences › File Handling › File Extension set to Use Upper Case (#25909).
pub(crate) fn suggested_copy_name(doc_name: &str, has_file: bool, copy_suffix: &str, lowercase_extension: bool) -> String {
    let stem = doc_name.rsplit_once('.').map_or(doc_name, |(a, _)| a);
    let suffix = if has_file { copy_suffix } else { "" };
    let extension = if lowercase_extension { "psd" } else { "PSD" };
    format!("{stem}{suffix}.{extension}")
}

/// File › Save a Copy: pick a name, encode with the export service, write; the document's path
/// and saved state are untouched. An action being recorded keeps it as a `file.saveACopy` step
/// with its path (#4373).
fn save_a_copy(app: &mut PhotocraftApp) -> Result<Value, String> {
    // The copy holds the committed text and its name, not the layer's provisional "Layer N" (#12047).
    crate::type_tool::commit_before_reading(app);
    // It keeps the Layer Mask Display Options the document shows, also inherited ones.
    app.own_mask_overlay();
    let doc = app.session.active().ok_or("no document")?.doc.clone();
    let has_file = app.session.active().is_some_and(|d| d.path.is_some());
    let handling = &app.session.prefs().file_handling;
    // The web build's download name keeps its lower-case extension (#25909).
    let lowercase_extension = handling.lowercase_extension || cfg!(target_arch = "wasm32");
    let suggested = suggested_copy_name(&doc.name, has_file, handling.copy_suffix(), lowercase_extension);
    // The copy is of the document as it was when asked.
    app.pick_save_copy(&suggested, doc.mode, doc.depth, move |app, path| {
        // An RGB Targa asks for its bits per pixel first, a DDS texture for its compression, a
        // JPEG for its JPEG Options and a TIFF for its TIFF Options; the copy is written from the
        // prompt.
        let parked = app.with_document(doc.id, |app| {
            if crate::targa_options_ui::wants_prompt(app, &path) {
                crate::targa_options_ui::park(app, path.clone(), true, "file.saveACopy")?;
                return Ok(true);
            }
            if crate::dds_options_ui::wants_prompt(&path) {
                crate::dds_options_ui::park(app, path.clone(), true, "file.saveACopy")?;
                return Ok(true);
            }
            if crate::jpeg_options_ui::wants_prompt(app, &path) {
                crate::jpeg_options_ui::park(app, path.clone(), true, "file.saveACopy")?;
                return Ok(true);
            }
            if crate::tiff_options_ui::wants_prompt(app, &path) {
                crate::tiff_options_ui::park(app, path.clone(), true, "file.saveACopy")?;
                return Ok(true);
            }
            if crate::pdf_options_ui::is_pdf_path(&path) {
                let waiting = crate::pdf_options_ui::Parked { copy_of: Some(doc.clone()), ..Default::default() };
                crate::pdf_options_ui::park(app, path.clone(), "file.saveACopy", waiting)?;
                return Ok(true);
            }
            Ok(false)
        })?;
        if parked {
            return Ok(json!({"path": path, "warnings": []}));
        }
        let r = write_copy(app, &doc, &path, crate::FormatChoices::default())?;
        let mut step = json!({"path": path});
        app.record_copy_overwrite(doc.id, &path, &mut step);
        photocraft_engine::actions_cmds::note_automation_step(&mut app.session, "file.saveACopy", &step);
        app.session.journal.push(("file.saveACopy".into(), step));
        Ok(r)
    })
}

/// Writes `doc` to `path` as a copy (Save a Copy, and its replayed action step): the document's
/// path and saved state are untouched. `choices` are the Targa, DDS and JPEG answers, when there
/// are any.
pub(crate) fn write_copy(app: &mut PhotocraftApp, doc: &photocraft_doc::Document, path: &str, choices: crate::FormatChoices) -> Result<Value, String> {
    // A copy is not Save or Save As: no Content Credentials warning (#16838).
    let settings = crate::ExportSettings { document_save: false, ..choices.apply(app.save_settings()) };
    let settings = app.with_pdf_choice(&choices, doc, path, settings, false)?;
    write_copy_with(app, doc, path, &settings)
}

/// [`write_copy`] with the export settings worked out.
pub(crate) fn write_copy_with(app: &mut PhotocraftApp, doc: &photocraft_doc::Document, path: &str, settings: &crate::ExportSettings) -> Result<Value, String> {
    app.check_mockup_export(doc, path, false)?;
    crate::app::ensure_memory_to_save(doc, path, settings)?;
    let export = app.services.export.as_ref().ok_or("no exporter configured")?;
    let (bytes, warnings) = export(doc, path, settings)?;
    let write = app.services.write.as_mut().ok_or("no writer configured")?;
    write(path, &bytes)?;
    // Over the document's own file, its later plain Saves keep what this copy holds (#28449).
    let merged = PhotocraftApp::written_merged_image(settings, doc);
    app.note_merged_image(doc.id, path, None, merged, true, false);
    app.detach_others_from_file(path, doc.id);
    app.restamp_own_file(doc.id, path);
    if let Some(st) = app.session.document_mut(doc.id) {
        // Over the document's own file, Revert goes back to the canvas that was written, not to the live one.
        st.copied_to(path, doc.canvas_state);
    }
    let template = "Saved a copy as {path}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("path", path)]);
    app.ui.status_error = false;
    let what = crate::i18n::fmt(tl!(template), &[("path", &crate::file_open::display_name(path))]);
    crate::notices::io_warnings(app, &what, &warnings);
    Ok(json!({"path": path, "warnings": warnings}))
}

/// Layer › Smart Objects › Export Contents: saves the contents file under its own name by default. It asks the
/// engine's rule first, as the greyed item does (one embedded smart object, or the one `params` name), so a call that
/// doesn't come from the menu opens no picker for a linked or a second smart object (#27007).
fn export_contents(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    if let Some(why) = app.session.disabled_reason_with("layer.smartObjects.exportContents", params) {
        return Err(why);
    }
    let st = app.session.active().ok_or("no document")?;
    let layer = photocraft_engine::commands::layer_param(&app.session, params).map_err(|e| e.to_string())?;
    // The contents as they were when asked, like Save a Copy.
    let (name, bytes) = photocraft_engine::smart_cmds::contents_of(&st.doc, layer).map_err(|e| e.to_string())?;
    app.pick_save(&name.clone(), move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let template = "Exported contents to {path}";
        app.ui.status = crate::i18n::fmt(tl!(template), &[("path", &path)]);
        app.ui.status_error = false;
        Ok(json!({"path": path, "fileName": name, "bytes": bytes.len()}))
    })
}

#[cfg(test)]
#[path = "apply_image_blending_list_tests.rs"]
mod apply_image_blending_list_tests;
#[cfg(test)]
#[path = "../../artboards_to_files_selected_tests.rs"]
mod artboards_to_files_selected_tests;
#[cfg(test)]
#[path = "../../artboards_to_pdf_dialog_tests.rs"]
mod artboards_to_pdf_dialog_tests;
#[cfg(test)]
#[path = "artboards_to_pdf_mode_tests.rs"]
mod artboards_to_pdf_mode_tests;
#[cfg(test)]
#[path = "../../artboards_to_pdf_selected_tests.rs"]
mod artboards_to_pdf_selected_tests;
#[cfg(test)]
#[path = "calculations_blending_list_tests.rs"]
mod calculations_blending_list_tests;
#[cfg(test)]
#[path = "calculations_channel_list_tests.rs"]
mod calculations_channel_list_tests;
#[cfg(test)]
#[path = "merge_hdr_local_controls_tests.rs"]
mod merge_hdr_local_controls_tests;
#[cfg(test)]
#[path = "../../new_artboard_dialog_fields_tests.rs"]
mod new_artboard_dialog_fields_tests;

#[cfg(test)]
#[path = "../../export_data_sets_folder_tests.rs"]
mod export_data_sets_folder_tests;

#[cfg(test)]
#[path = "batch_sticky_settings_tests.rs"]
mod batch_sticky_settings_tests;

#[cfg(test)]
#[path = "interpret_footage_opening_tests.rs"]
mod interpret_footage_opening_tests;

/// The longest name Convert to Linked suggests, leaving room in a 255-byte file name for the atomic writer's temporary suffix.
const MAX_SUGGESTED_NAME_BYTES: usize = 200;

/// The name Convert to Linked suggests (#26920): the layer's name plus the extension of the embedded file. Each character a
/// file name can't hold becomes `_` (the other Save dialogs do the same; a `/` would otherwise count as a folder and keep the
/// dialog out of its usual start folder), and a name that is empty or only spaces and dots becomes "layer". Contents that are a
/// vector file, a camera raw or a PDF, a file without an extension, and a layer name that already ends in the extension were not
/// measured in the reference application: they keep the embedded file's name. A gzipped XCF (`.xcf.gz`) counts as one
/// extension, and the suggestion stays within `MAX_SUGGESTED_NAME_BYTES`.
fn convert_to_linked_suggestion(layer_name: &str, embedded_name: &str, bytes: &[u8]) -> (String, Option<String>) {
    // A gzipped XCF is recognised only by `.xcf.gz` (or `.xcfgz`), so `.xcf.gz` is one extension: `.gz` alone would not open.
    let tail = embedded_name.len().checked_sub(".xcf.gz".len());
    let gz_xcf = tail.is_some_and(|at| embedded_name.as_bytes()[at..].eq_ignore_ascii_case(b".xcf.gz"));
    let ext = if gz_xcf {
        // The byte before the cut is the ASCII `.`, so the cut is on a character boundary.
        Some(&embedded_name[embedded_name.len() - "xcf.gz".len()..])
    } else {
        std::path::Path::new(embedded_name).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty())
    };
    let Some(ext) = ext else {
        return (embedded_name.to_string(), None);
    };
    let lower = ext.to_ascii_lowercase();
    let not_measured =
        matches!(lower.as_str(), "svg" | "svgz" | "ai" | "eps" | "pdf" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "pef" | "srw")
            || photocraft_io::svg::is_svg(bytes)
            || photocraft_io::raw::is_raw(bytes)
            || bytes.starts_with(b"%PDF");
    if not_measured {
        return (embedded_name.to_string(), None);
    }
    if layer_name.to_lowercase().ends_with(&format!(".{lower}")) {
        return (embedded_name.to_string(), Some(lower));
    }
    // The default name after placing `art.xcf.gz` is `art.xcf`: keep it from becoming `art.xcf.xcf.gz`.
    let layer_name = match layer_name.len().checked_sub(".xcf".len()) {
        Some(at) if gz_xcf && layer_name.as_bytes()[at..].eq_ignore_ascii_case(b".xcf") => &layer_name[..at],
        _ => layer_name,
    };
    // Room in a 255-byte file name component for the writer's temporary suffix, as the Export dialog leaves; the name is cut
    // before cleaning (the replaced characters are one byte each) and `portable_device_name` adds at most one byte.
    let limit = MAX_SUGGESTED_NAME_BYTES.saturating_sub(ext.len() + 1 + 1);
    let layer_name = &layer_name[..layer_name.floor_char_boundary(limit)];
    let stem: String = layer_name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let stem = if stem.chars().all(|c| c.is_whitespace() || c == '.') { "layer".to_string() } else { photocraft_engine::file_cmds::portable_device_name(stem) };
    (format!("{stem}.{ext}"), Some(lower))
}

#[cfg(test)]
#[path = "convert_to_linked_name_tests.rs"]
mod convert_to_linked_name_tests;
