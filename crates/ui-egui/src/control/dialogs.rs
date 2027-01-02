//! The app's `ui.dialog.*` control surface and the `{ui:{…}}` requests on a hosted workspace.
//!
//! Every dialog is on the framework's `DialogHost`; a request names it by the id `ui.inspect` lists, or `"top"`
//! (`craft::automation::dialogs::dialog_id`). Production's field and choice names map to the framework's field ids
//! through [`FIELD_KEYS`], in one place for every dialog type.

use craft::automation::dialogs::dialog_id;
use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use super::params::{err, ok};
use super::{ControlRequest, Reply};
use crate::PhotocraftApp;

use super::dispatch::wait_param;

/// One opener: reads its own params and returns the opened id or the refusal text.
type Opener = fn(&mut PhotocraftApp, &egui::Context, &Value) -> Result<DialogId, String>;

/// The `ui.dialog.open` kinds. Production also accepts the capitalised spellings (`NewDocument`, `About`,
/// `ColorPicker`, `LayerStyle`, `Command`); [`open`] lowercases the first letter before the lookup.
pub(crate) const KINDS: &[(&str, Opener)] = &[
    ("newDocument", |app, _, _| Ok(crate::new_doc_ui::open(app))),
    ("about", open_about),
    ("colorPicker", open_color_picker),
    ("layerStyle", |app, _, p| crate::layer_style::open(app, p.get("effect").and_then(Value::as_str)).ok_or_else(|| crate::layer_style::refusal(app))),
    ("newCropPreset", |app, _, _| {
        crate::crop_presets::open_new(app).ok_or_else(|| "nothing to save: set W and H (W x H x Resolution) or a ratio first".to_string())
    }),
    ("deleteCropPreset", |app, _, _| crate::crop_presets::open_delete(app).ok_or_else(|| "no crop presets are saved".to_string())),
    ("command", |app, _, p| {
        let Some(cmd) = p.get("command").and_then(Value::as_str) else { return Err("command dialogs need `command`".into()) };
        let label = photocraft_engine::commands::find(cmd).map(|c| c.label).unwrap_or(cmd);
        crate::dialogs::open_command_dialog(app, cmd, label)
    }),
    ("justification", |app, _, _| crate::type_tool::justification_dialog::open(app)),
    ("hyphenation", |app, _, _| crate::type_tool::hyphenation_dialog::open(app)),
    ("newSnapshot", |app, _, _| crate::snapshot_dialog::open(app).ok_or_else(|| "no document is open".to_string())),
    ("newBrushPreset", |app, _, _| Ok(crate::brush_preset_dialog::open(app, None))),
    ("newToolPreset", |app, _, _| {
        let tool = app.ui.tool;
        crate::panels::preset_panels::new_tool_preset::open(app, tool)
    }),
    ("channelOptions", |app, _, p| match p.get("channel") {
        Some(channel) => crate::channel_options_ui::open(app, channel).ok_or_else(|| "no channel to show options for".to_string()),
        None => crate::channel_options_ui::open_new_channel(app),
    }),
    ("mergeChannels", |app, _, _| crate::dialogs::merge_channels_ui::open(app).ok_or_else(|| "Merge Channels needs open documents".to_string())),
    ("formatOptions", |app, ctx, p| {
        if p.get("format").and_then(Value::as_str).is_none() || p.get("path").and_then(Value::as_str).is_none() {
            return Err("formatOptions needs `format` and `path`".into());
        }
        crate::dialogs::format_prompts::open(app, ctx, p)
    }),
];

fn open_about(app: &mut PhotocraftApp, _ctx: &egui::Context, p: &Value) -> Result<DialogId, String> {
    use craft::ui::patterns::form_dialogs::AboutTab;
    let tab = match p.get("tab").and_then(Value::as_str) {
        None | Some("about") => AboutTab::About,
        Some("contributors") => AboutTab::Contributors,
        Some("models") => AboutTab::Models,
        Some(other) => return Err(format!("unknown About tab `{other}` (about, contributors, models)")),
    };
    Ok(crate::credits::open_about(app, tab))
}

/// The colour picker kind: a text style's colour, a Layer Style effect's colour, or the foreground or background.
fn open_color_picker(app: &mut PhotocraftApp, _ctx: &egui::Context, p: &Value) -> Result<DialogId, String> {
    let s = |key: &str| p.get(key).and_then(Value::as_str);
    if let Some(style) = p.get("textStyle") {
        if ["parent", "effect", "field", "target"].iter().any(|key| p.get(*key).is_some()) {
            return Err("textStyle cannot be combined with another picker target".into());
        }
        let Some(style) = style.as_object().filter(|s| s.keys().all(|k| k == "kind" || k == "id")) else {
            return Err("textStyle needs kind and id only".into());
        };
        let Some(kind) = style.get("kind").cloned().and_then(|v| serde_json::from_value::<crate::type_panels_ui::color_picker::Kind>(v).ok()) else {
            return Err("textStyle kind must be character or paragraph".into());
        };
        let Some(id) = style.get("id").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok()) else {
            return Err("textStyle id must be a u32 integer".into());
        };
        // PLAN: assumed `type_panels_ui::color_picker::open(app, kind, id) -> Result<DialogId, String>` (panels-w42).
        return crate::type_panels_ui::color_picker::open(app, kind, id);
    }
    if p.get("parent").is_some() {
        // The parent is the dialog id `ui.inspect` lists (a string of its number).
        let parent = p.get("parent").and_then(|id| id.as_u64().or_else(|| id.as_str().and_then(|id| id.parse().ok())));
        let (Some(parent), Some(effect), Some(field)) = (parent, s("effect"), s("field")) else {
            return Err("need the Layer Style dialog's id as `parent` and string `effect` and `field`".into());
        };
        let stop = match p.get("stop") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64().and_then(|i| usize::try_from(i).ok()) {
                Some(i) => Some(i),
                None => return Err("`stop` must be a non-negative integer".into()),
            },
        };
        // PLAN: assumed `layer_style::color_picker::open(..) -> Result<DialogId, String>` (dialogs-w35).
        return crate::layer_style::color_picker::open(app, parent, effect, field, stop);
    }
    if p.get("effect").is_some() || p.get("field").is_some() {
        return Err("Layer Style color pickers need `parent`".into());
    }
    let target = if s("target") == Some("background") { "background" } else { "foreground" };
    // PLAN: assumed `color_picker_ui::open(app, target: &str) -> DialogId` (dialogs-w37).
    Ok(crate::color_picker_ui::open(app, target))
}

// ---- the dialog and its fields ----

fn host(app: &PhotocraftApp) -> &craft::ui::dialog::DialogHost {
    &app.framework.dialogs
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> Value {
    host(app).open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap_or(Value::Null)
}

fn key_of(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    host(app).open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.key)
}

/// Which dialog a [`FieldKey`] row applies to. `StackDialog::key` is `None` for the prompts, so those match by type
/// or tag.
#[derive(Clone, Copy)]
pub(crate) enum Which {
    /// The dialog's `OpenDialog.key`.
    Key(&'static str),
    /// A test on the app and the dialog id.
    Is(fn(&PhotocraftApp, DialogId) -> bool),
}

/// Builds the framework field pairs from the dialog's current `json_fields` and a production value.
type FieldBuilder = fn(current: &Value, value: &Value) -> Vec<(String, Value)>;

/// One production field name and how it reaches the framework's field.
pub(crate) struct FieldKey {
    /// The dialog the row applies to.
    pub which: Which,
    /// The production field name.
    pub from: &'static str,
    /// The framework field id; unused when `with` is set.
    pub to: &'static str,
    /// Production value to framework value, for a string value.
    pub values: &'static [(&'static str, &'static str)],
    /// Builds the pairs to set from the dialog's current `json_fields` and the value, for a field that is not a
    /// one-to-one rename.
    pub with: Option<FieldBuilder>,
}

fn is_prompt<T: std::any::Any>(app: &PhotocraftApp, id: DialogId) -> bool {
    crate::dialogs::alerts::prompt_tagged::<T>(app) == Some(id)
}

/// The rasterize question of a filter on a type layer (its Alternate converts to a Smart Object).
fn is_rasterize_filter(app: &PhotocraftApp, id: DialogId) -> bool {
    is_prompt::<crate::dialogs::rasterize_prompt::Rasterize>(app, id)
        && crate::dialogs::alerts::prompt_tag::<crate::dialogs::rasterize_prompt::Rasterize>(app).is_some_and(|tag| tag.is_filter())
}

/// The rasterize question of a painting tool (its Alternate, where offered, is Learn More).
fn is_rasterize_painting(app: &PhotocraftApp, id: DialogId) -> bool {
    is_prompt::<crate::dialogs::rasterize_prompt::Rasterize>(app, id)
        && crate::dialogs::alerts::prompt_tag::<crate::dialogs::rasterize_prompt::Rasterize>(app).is_some_and(|tag| !tag.is_filter())
}

fn is_unsaved(app: &PhotocraftApp, id: DialogId) -> bool {
    host(app).get_by_id::<craft::ui::dialog::HostedUnsavedChangesDialog>(id).is_some()
}

/// Whether confirming dialog `id` answers the unsaved-changes prompt with Save.
pub(crate) fn is_save_answer(app: &PhotocraftApp, id: DialogId) -> bool {
    is_unsaved(app, id) && fields_of(app, id)["choice"] == "save"
}

fn is_profile(app: &PhotocraftApp, id: DialogId) -> bool {
    host(app).get_by_id::<craft::color_ui::ui::ProfileMismatchDialog>(id).is_some()
}

fn is_color_picker(app: &PhotocraftApp, id: DialogId) -> bool {
    // PLAN: assumed facade path of `ColorPickerDialog`.
    host(app).get_by_id::<craft::color_ui::ui::ColorPickerDialog>(id).is_some()
}

/// Export As's `scale` (percent) is the dialog's `size`, as the scale variant of its serde form.
fn export_scale(_: &Value, v: &Value) -> Vec<(String, Value)> {
    vec![pair("size", json!({"Scale": v}))]
}

/// The mask-trash prompt of a vector mask (the layer-mask prompt has the same tag type, other answers).
fn is_vector_trash(app: &PhotocraftApp, id: DialogId) -> bool {
    host(app).get_by_id::<craft::ui::dialog::StandardPrompt>(id).is_some_and(|prompt| matches!(prompt.kind(), craft::ui::dialog::PromptKind::TrashVectorMask))
}

const CANCEL: (&str, &str) = ("cancel", "cancel");

macro_rules! prompt {
    ($tag:ty, $values:expr) => {
        FieldKey { which: Which::Is(is_prompt::<$tag>), from: "choice", to: "choice", values: $values, with: None }
    };
}

fn pair(field: &str, value: Value) -> (String, Value) {
    (field.to_string(), value)
}

fn save_all(_: &Value, _: &Value) -> Vec<(String, Value)> {
    vec![pair("applyToAll", json!(true)), pair("choice", json!("save"))]
}

fn dont_save_all(_: &Value, _: &Value) -> Vec<(String, Value)> {
    vec![pair("applyToAll", json!(true)), pair("choice", json!("dontSave"))]
}

/// A blend label such as "Multiply" to the Blend row's id; a string `parse_blend` refuses passes through so the
/// row refuses it.
fn blend_id(value: &Value) -> Value {
    value.as_str().and_then(photocraft_engine::commands::parse_blend).map(|mode| json!(mode.key().to_string())).unwrap_or_else(|| value.clone())
}

// PLAN: the framework field ids `mode` (Fill, Stroke) and `blend` (Smart Filter) are assumed (dialogs-w22 by request).
fn mode_row(_: &Value, v: &Value) -> Vec<(String, Value)> {
    vec![pair("mode", blend_id(v))]
}

fn blend_row(_: &Value, v: &Value) -> Vec<(String, Value)> {
    vec![pair("blend", blend_id(v))]
}

fn merge_documents(_: &Value, v: &Value) -> Vec<(String, Value)> {
    v.as_array().map(|ids| ids.iter().take(4).enumerate().map(|(i, id)| (format!("channel{}", i + 1), id.clone())).collect()).unwrap_or_default()
}

fn center_with(current: &Value, v: &Value, axis: usize) -> Vec<(String, Value)> {
    let mut center = current.get("center").and_then(|c| serde_json::from_value::<[f64; 2]>(c.clone()).ok()).unwrap_or([50.0, 50.0]);
    if let Some(fraction) = v.as_f64() {
        center[axis] = fraction * 100.0;
    }
    vec![pair("center", json!(center))]
}

fn center_x(current: &Value, v: &Value) -> Vec<(String, Value)> {
    center_with(current, v, 0)
}

fn center_y(current: &Value, v: &Value) -> Vec<(String, Value)> {
    center_with(current, v, 1)
}

fn slice_background(_: &Value, v: &Value) -> Vec<(String, Value)> {
    vec![pair("background", if v.as_str() == Some("none") { Value::Null } else { v.clone() })]
}

fn dropped(_: &Value, _: &Value) -> Vec<(String, Value)> {
    Vec::new()
}

fn liquify_backdrop(_: &Value, v: &Value) -> Vec<(String, Value)> {
    let backdrop = if v.as_str() == Some("all") { json!("allLayers") } else { json!({"layer": v}) };
    vec![pair("backdrop", backdrop)]
}

/// Production names to framework field ids, for every dialog type; the first row whose dialog and `from` match wins.
pub(crate) const FIELD_KEYS: &[FieldKey] = &[
    FieldKey { which: Which::Is(is_vector_trash), from: "choice", to: "choice", values: &[("delete", "proceed"), CANCEL], with: None },
    prompt!(crate::dialogs::mask_trash_prompt::MaskTrash, &[("apply", "proceed"), ("delete", "alternate"), CANCEL]),
    // Alternate converts to a Smart Object on a filter's question and is Learn More on a painting tool's: each name
    // maps only where it means that, so the other passes through and the prompt refuses it.
    FieldKey {
        which: Which::Is(is_rasterize_filter),
        from: "choice",
        to: "choice",
        values: &[("rasterize", "proceed"), ("smartObject", "alternate"), CANCEL],
        with: None,
    },
    FieldKey {
        which: Which::Is(is_rasterize_painting),
        from: "choice",
        to: "choice",
        values: &[("rasterize", "proceed"), ("learnMore", "alternate"), CANCEL],
        with: None,
    },
    prompt!(crate::dialogs::preset_group_prompt::PresetClash, &[("new", "proceed"), ("replace", "alternate"), CANCEL]),
    prompt!(crate::workspace_ui::DeleteAsk, &[("yes", "proceed"), ("no", "cancel")]),
    prompt!(crate::workspace_ui::ReplaceAsk, &[("yes", "proceed"), ("no", "cancel"), CANCEL]),
    prompt!(crate::dialogs::live_shape_prompt::LiveShapeAsk, &[("yes", "proceed"), ("no", "cancel"), CANCEL]),
    prompt!(crate::dialogs::assign_profile_layers_alert::AssignProfileAsk, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::convert_profile_smart_alert::ConvertSmartAsk, &[("rasterize", "proceed"), ("dontRasterize", "alternate"), CANCEL]),
    prompt!(crate::dialogs::warp_grid_prompt::WarpGridAsk, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::warp_text_faux_bold_prompt::WarpFauxBold, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::convert_layers_filters_prompt::ConvertLayersFilters, &[("yes", "proceed"), ("no", "alternate")]),
    prompt!(crate::dialogs::convert_smart_filters_info::ConvertInfo, &[("ok", "proceed")]),
    prompt!(crate::dialogs::flatten_hidden_alert::FlattenHidden, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::trap_ui::FlattenLayers, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::purge_prompt::PurgeAsk, &[("ok", "proceed"), CANCEL]),
    prompt!(crate::dialogs::restore_all_frames_prompt::RestoreAllAsk, &[("discard", "proceed"), CANCEL]),
    prompt!(crate::dialogs::delete_group_alert::PendingGroupDelete, &[("groupAndContents", "proceed"), ("groupOnly", "alternate"), CANCEL]),
    prompt!(crate::dialogs::delete_layer_comp_prompt::DeleteComp, &[("yes", "proceed"), ("no", "cancel"), CANCEL]),
    prompt!(crate::dialogs::delete_layer_prompt::PendingDelete, &[("delete", "proceed"), CANCEL]),
    prompt!(crate::dialogs::delete_layer_prompt::MenuDelete, &[("yes", "proceed"), ("no", "cancel"), CANCEL]),
    prompt!(crate::dialogs::delete_text_styles_prompt::DeleteStyles, &[("yes", "proceed"), ("no", "cancel"), CANCEL]),
    prompt!(crate::panels::libraries_panel::DeleteAsk, &[("delete", "proceed"), CANCEL]),
    prompt!(crate::dialogs::convert_layers_prompt::RetainTransforms, &[("yes", "proceed"), ("no", "alternate"), CANCEL]),
    prompt!(crate::dialogs::type_styles_clash_prompt::StylesClash, &[("replace", "proceed"), ("skip", "alternate"), CANCEL]),
    prompt!(crate::dialogs::open_prompt::DamageTag, &[("continue", "proceed"), ("open", "proceed"), CANCEL]),
    prompt!(crate::dialogs::open_prompt::MemoryTag, &[("continue", "proceed"), ("open", "proceed"), CANCEL]),
    prompt!(crate::dialogs::disk_change_prompt::HeldSave, &[CANCEL]),
    #[cfg(not(target_arch = "wasm32"))]
    prompt!(crate::doc_watch::ReloadAsk, &[("reload", "proceed"), CANCEL]),
    FieldKey { which: Which::Is(is_unsaved), from: "choice", to: "choice", values: &[], with: None },
    FieldKey { which: Which::Is(is_unsaved), from: "choice", to: "choice", values: &[("saveAll", "save")], with: Some(save_all) },
    FieldKey { which: Which::Is(is_unsaved), from: "choice", to: "choice", values: &[("dontSaveAll", "dontSave")], with: Some(dont_save_all) },
    FieldKey {
        which: Which::Is(is_profile),
        from: "action",
        to: "action",
        values: &[("preserve", "useEmbedded"), ("convert", "convertToWorking"), ("discard", "discard")],
        with: None,
    },
    FieldKey { which: Which::Is(is_color_picker), from: "webOnly", to: "webColors", values: &[], with: None },
    FieldKey { which: Which::Key("edit.fill"), from: "mode", to: "mode", values: &[], with: Some(mode_row) },
    FieldKey { which: Which::Key("edit.stroke"), from: "mode", to: "mode", values: &[], with: Some(mode_row) },
    FieldKey { which: Which::Key("layer.smartFilter.blendingOptions"), from: "blend", to: "blend", values: &[], with: Some(blend_row) },
    FieldKey { which: Which::Key("channel.mergeChannels"), from: "documents", to: "", values: &[], with: Some(merge_documents) },
    FieldKey { which: Which::Key("filter.blur.radialBlur"), from: "centerX", to: "center", values: &[], with: Some(center_x) },
    FieldKey { which: Which::Key("filter.blur.radialBlur"), from: "centerY", to: "center", values: &[], with: Some(center_y) },
    FieldKey { which: Which::Key("slice.set"), from: "kind", to: "kind", values: &[("table", "htmlText")], with: None },
    FieldKey { which: Which::Key("slice.set"), from: "background", to: "background", values: &[], with: Some(slice_background) },
    FieldKey { which: Which::Key("slice.divide"), from: "horizontal", to: "rows", values: &[], with: None },
    FieldKey { which: Which::Key("slice.divide"), from: "vertical", to: "columns", values: &[], with: None },
    FieldKey { which: Which::Key("slice.divide"), from: "number", to: "", values: &[], with: Some(dropped) },
    FieldKey { which: Which::Key("file.exportAs"), from: "scale", to: "", values: &[], with: Some(export_scale) },
    FieldKey { which: Which::Key("filter.liquify"), from: "backdropUse", to: "backdrop", values: &[], with: Some(liquify_backdrop) },
];

/// What `ui.dialog.set` sets for a production `field` and `value`: the rows' pairs, or the field unchanged (a
/// parameter dialog's keys are the engine's).
pub(crate) fn map_request(app: &PhotocraftApp, id: DialogId, field: &str, value: Value) -> Vec<(String, Value)> {
    let key = key_of(app, id);
    let current = fields_of(app, id);
    for row in FIELD_KEYS {
        let hit = match row.which {
            Which::Key(k) => key.as_deref() == Some(k),
            Which::Is(is) => is(app, id),
        };
        // A row with `with` and a plain row for one prompt (the unsaved prompt) are told apart by the value.
        let fits = row.with.is_none() || row.values.is_empty() || value.as_str().is_some_and(|v| row.values.iter().any(|(from, _)| *from == v));
        let plain_shadowed = row.with.is_none()
            && row.values.is_empty()
            && FIELD_KEYS.iter().any(|r| {
                r.from == field
                    && r.with.is_some()
                    && matches!((r.which, row.which), (Which::Is(a), Which::Is(b)) if a as usize == b as usize)
                    && value.as_str().is_some_and(|v| r.values.iter().any(|(from, _)| *from == v))
            });
        if !hit || row.from != field || !fits || plain_shadowed {
            continue;
        }
        if let Some(with) = row.with {
            return with(&current, &value);
        }
        let mapped = value.as_str().and_then(|v| row.values.iter().find(|(from, _)| *from == v)).map_or(value, |(_, to)| json!(to));
        return vec![(row.to.to_string(), mapped)];
    }
    let value = if key.as_deref() == Some("layer.new.artboard") { crate::view_cmds::dialogs::new_artboard_size_write(field, value) } else { value };
    vec![(field.to_string(), hex_as_color(&current, field, value))]
}

/// A `#rrggbb` string sent to a colour row, as the three 0..=1 components the row keeps.
fn hex_as_color(current: &Value, field: &str, value: Value) -> Value {
    let is_color_row = current.get(field).and_then(Value::as_array).is_some_and(|c| c.len() == 3 && c.iter().all(Value::is_number));
    match value.as_str().filter(|_| is_color_row).and_then(craft::theme::Srgba::from_hex) {
        Some(c) => json!([c.r, c.g, c.b]),
        None => value,
    }
}

/// Whether the prompt `id` holds Cancel as its answer.
fn answers_cancel(app: &PhotocraftApp, id: DialogId) -> bool {
    fields_of(app, id)["choice"] == "cancel"
}

/// The command a hosted dialog's confirm is judged as, with its params; `None` when it runs no command.
fn command_of(app: &PhotocraftApp, id: DialogId, choice: &str) -> Option<(String, Value)> {
    if is_unsaved(app, id) {
        return if choice == "cancel" { None } else { crate::discard_ui::pending_command(app) };
    }
    // Reload replaces the unsaved changes with the file, as File › Revert does.
    #[cfg(not(target_arch = "wasm32"))]
    if is_prompt::<crate::doc_watch::ReloadAsk>(app, id) {
        return (!answers_cancel(app, id)).then(|| ("file.revert".into(), json!({})));
    }
    // The grid change that OK on the Warp Grid question runs is judged as the command it stands for, by the answer the
    // question holds (a choice the request gave is set by now, one it left out is the one set before). So is the
    // deletion that Yes on the Layer Comps question runs.
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::warp_grid_prompt::command_of(app, id).or_else(|| crate::dialogs::delete_layer_comp_prompt::command_of(app, id))
    {
        return Some(command);
    }
    // Yes on the question before a workspace is deleted is judged as that deletion.
    if !answers_cancel(app, id)
        && let Some(command) = crate::workspace_ui::delete_question_command(app, id)
    {
        return Some(command);
    }
    // Yes on the menu's Delete Layer / Delete Hidden Layers question is judged as the delete command it runs.
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::delete_layer_prompt::held_command(app, id)
    {
        return Some(command);
    }
    // Yes on New Workspace's question is judged as the save that replaces the workspace.
    if is_prompt::<crate::workspace_ui::ReplaceAsk>(app, id) {
        return if answers_cancel(app, id) { None } else { crate::workspace_ui::replace_question_command(app) };
    }
    // OK on Purge's question is judged as the purge it holds back.
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::purge_prompt::command_of(app, id)
    {
        return Some(command);
    }
    // So is Discard on Restore All Frames' question (#30677).
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::restore_all_frames_prompt::command_of(app, id)
    {
        return Some(command);
    }
    // Scratch Disk Preferences has no dialog key, so it is judged here, before the key is read, as the preference
    // change its OK runs.
    if let Some(command) = crate::prefs_ui::scratch_launch_command(app, id) {
        return Some(command);
    }
    let key = key_of(app, id)?;
    let fields = fields_of(app, id);
    match key.as_str() {
        "workspace.new" => Some(("window.workspace.newWorkspace".into(), fields)),
        "workspace.delete" => Some(("window.workspace.deleteWorkspace".into(), json!({"name": fields.get("name")}))),
        _ => hosted_command(app, id),
    }
}

/// The command a hosted parameter dialog stands for, with its values: the dialog's key, when the key is a command (an
/// engine command or a shell one such as `file.save`). Automation is judged for it when the dialog is confirmed.
pub(crate) fn hosted_command(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    // Scratch Disk Preferences is judged as the preference change its OK runs.
    if let Some(command) = crate::prefs_ui::scratch_launch_command(app, id) {
        return Some(command);
    }
    // OK on Purge's question is judged as the purge it holds back, when `dialogs::confirm` answers it (a drawn OK and
    // Enter are judged by the question's own answer).
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::purge_prompt::command_of(app, id)
    {
        return Some(command);
    }
    // So is Discard on Restore All Frames' question (#30677).
    if !answers_cancel(app, id)
        && let Some(command) = crate::dialogs::restore_all_frames_prompt::command_of(app, id)
    {
        return Some(command);
    }
    // The question of Load Character Styles and Load Paragraph Styles reads the picked file at the answer; Cancel reads nothing.
    if !answers_cancel(app, id)
        && let Some(command) = crate::type_panels_ui::character_styles_load::held_command(app, id)
    {
        return Some(command);
    }
    let key = key_of(app, id)?;
    // Open SVG's OK opens the file the dialog was opened for: it is judged as `file.open` of it.
    if key == crate::dialogs::svg_open_ui::KEY {
        return crate::dialogs::svg_open_ui::command(app);
    }
    // Merge to HDR Pro's source dialog is no command, but its OK reads the files it lists (#14013): it is judged as
    // the merge it collects the sources for, with those files as `paths`.
    if key == crate::dialogs::hdr_sources_dialog::KEY {
        use crate::dialogs::hdr_sources_dialog as sources;
        let fields = fields_of(app, id);
        let paths = fields.get(sources::FILES).cloned().unwrap_or_else(|| json!([]));
        let align = fields.get(sources::ALIGN).cloned().unwrap_or(Value::Bool(true));
        return Some((sources::COMMAND.to_owned(), json!({"paths": paths, "useOpenDocuments": false, "align": align})));
    }
    // Script Events Manager's "Add an Event" sub-dialog is no command, but its OK keeps a custom event in the Script
    // Events preferences (#26531): it is judged as the manager command it runs, with the values it gives it.
    if key == crate::dialogs::file_forms::ADD_EVENT {
        use crate::dialogs::file_forms::{EVENT_LABEL, EVENT_NAME, SCRIPT_EVENTS};
        let fields = fields_of(app, id);
        let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_owned();
        return Some((SCRIPT_EVENTS.to_owned(), json!({"addEvent": {"name": text(EVENT_NAME), "label": text(EVENT_LABEL)}})));
    }
    // Save As's ICC Profile question is no command, but its OK writes the file it holds back (#26063): it is judged as
    // that Save As, with the picked path and the box's answer.
    if key == crate::save_as_icc_ui::KIND {
        let embed = fields_of(app, id).get(crate::save_as_icc_ui::EMBED).and_then(Value::as_bool).unwrap_or(true);
        return Some(crate::save_as_icc_ui::held_command(app, embed));
    }
    // New Channel opened by Alt on Save selection as channel runs `select.saveSelection`, so it is judged as that.
    if host(app).get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).is_some()
        && let Some(command) = crate::channel_options_ui::save_selection_command(app, &key, &fields_of(app, id))
    {
        return Some(command);
    }
    // Custom Grid Size is judged as the grid change its OK runs, with the columns and rows it gives.
    if crate::transform_tool::owns_custom_grid(&key) {
        return crate::transform_tool::custom_grid_command(fields_of(app, id));
    }
    // Justification is judged as the `type.setStyle` its OK runs, with the target it opened on and its values.
    if crate::type_tool::justification_dialog::owns(&key) {
        return crate::type_tool::justification_dialog::command(app, id);
    }
    // Character Style Options is judged as the style change its OK runs.
    if let Some(command) = crate::type_panels_ui::options_dialog::command(app, id) {
        return Some(command);
    }
    // An adjustment layer's New Layer step is judged as the command its OK runs, with the values it gives it.
    if host(app).get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).is_some() && key.starts_with(crate::dialogs::new_layer_ui::STEP_PREFIX) {
        // The values it runs with: opacity as a fraction, the mode normalized, the name trimmed.
        let fields = fields_of(app, id);
        let values = serde_json::from_value::<craft::ui::patterns::form_dialogs::DialogFields>(fields.clone())
            .map_or(fields, |f| crate::dialogs::new_layer_ui::params(&f));
        return crate::dialogs::new_layer_ui::step_command(&key, values);
    }
    (host(app).get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).is_some() && crate::menus::is_live(&key)).then(|| {
        let params = crate::dialogs::filter_dialog::with_exr_parts_source(app, &key, fields_of(app, id));
        (key, params)
    })
}

// ---- ui.dialog.* ----

/// Answers `ui.dialog.{open, set, confirm, cancel, apply}`; `None` for any other method.
pub(crate) fn method(app: &mut PhotocraftApp, ctx: &egui::Context, req: &ControlRequest) -> Option<Reply> {
    let p = &req.params;
    use crate::dialogs::find_replace_ui as find;
    use crate::dialogs::match_font_ui as match_font;
    if req.method == "ui.dialog.open" {
        if p.get("kind").and_then(Value::as_str).is_some_and(|kind| kind.eq_ignore_ascii_case(find::CONTROL_ID)) {
            return Some(Reply::from_result(find::open(app)));
        }
        if p.get("kind").and_then(Value::as_str).is_some_and(|kind| kind.eq_ignore_ascii_case(match_font::CONTROL_ID)) {
            return Some(Reply::from_result(match_font::open(app)));
        }
        return Some(open(app, ctx, p));
    }
    if p.get("dialog").and_then(Value::as_str) == Some(find::CONTROL_ID) {
        return Some(match req.method.as_str() {
            "ui.dialog.set" => match p.get("field").and_then(Value::as_str) {
                Some(field) => Reply::from_result(find::set_field(app, field, p.get("value").cloned().unwrap_or(Value::Null))),
                None => err("need `dialog` and `field`"),
            },
            "ui.dialog.confirm" => Reply::from_result(find::command(app, p.get("action").and_then(Value::as_str).unwrap_or("done"))),
            "ui.dialog.cancel" => Reply::from_result(find::close(app)),
            _ => err("unknown Find and Replace dialog method"),
        });
    }
    // Match Font draws outside the host: `box`, `script`, `font` (a result) and `favorite` (its star) are set;
    // confirm `search` runs the search and waits for it, confirm `ok` (the default) is OK.
    if p.get("dialog").and_then(Value::as_str) == Some(match_font::CONTROL_ID) {
        return Some(match req.method.as_str() {
            "ui.dialog.set" => match p.get("field").and_then(Value::as_str) {
                Some(field) => Reply::from_result(match_font::set_field(app, field, p.get("value").cloned().unwrap_or(Value::Null))),
                None => err("need `dialog` and `field`"),
            },
            "ui.dialog.confirm" => Reply::from_result(match_font::command(app, p.get("action").and_then(Value::as_str).unwrap_or("ok"))),
            "ui.dialog.cancel" => {
                match_font::cancel(app);
                ok(Value::Null)
            }
            _ => err("unknown Match Font dialog method"),
        });
    }
    if !matches!(req.method.as_str(), "ui.dialog.set" | "ui.dialog.confirm" | "ui.dialog.cancel" | "ui.dialog.apply") {
        return None;
    }
    // Keyboard Shortcuts and Menus draws outside the host: Cancel closes it; its changes go through
    // `edit.keyboardShortcuts` params (#15544).
    if p.get("dialog").and_then(Value::as_str) == Some(crate::prefs_ui::shortcuts::CONTROL_ID) {
        return Some(match req.method.as_str() {
            "ui.dialog.cancel" if crate::prefs_ui::shortcuts::cancel(app) => ok(Value::Null),
            "ui.dialog.cancel" => err("Keyboard Shortcuts and Menus is not open"),
            _ => err("Keyboard Shortcuts and Menus takes its changes as `edit.keyboardShortcuts` params; `ui.dialog.cancel` closes it"),
        });
    }
    // The unsaved-changes prompt is listed as "discard" and answered by that id.
    let id = if p.get("dialog").and_then(Value::as_str) == Some(crate::discard_ui::CONTROL_ID) {
        match crate::discard_ui::host_id(app) {
            Some(id) => id,
            None => return Some(err("no unsaved-changes prompt is open")),
        }
    } else {
        match dialog_id(host(app), p) {
            Ok(id) => id,
            Err(e) => return Some(err(e)),
        }
    };
    // The history copy picker is chosen and confirmed in the editor; a control client may only close it.
    if req.method != "ui.dialog.cancel" && key_of(app, id).as_deref().is_some_and(crate::dialogs::history_copy::owns) {
        return Some(err("Choose and confirm the history copy in the editor; `ui.dialog.cancel` closes it."));
    }
    // Save as PDF writes the file the person picked, with their authority: they choose and confirm it.
    if req.method != "ui.dialog.cancel" && crate::dialogs::pdf_options_ui::is_open_as(app, id) {
        return Some(err("Choose and confirm Save as PDF in the editor; `ui.dialog.cancel` closes it and `app.save` takes the same choices."));
    }
    Some(match req.method.as_str() {
        "ui.dialog.set" => set(app, ctx, id, p),
        "ui.dialog.confirm" => confirm(app, ctx, id, p),
        "ui.dialog.cancel" => cancel(app, ctx, id),
        _ => apply(app, id),
    })
}

fn open(app: &mut PhotocraftApp, ctx: &egui::Context, p: &Value) -> Reply {
    let kind = p.get("kind").and_then(Value::as_str).unwrap_or("");
    let mut chars = kind.chars();
    let normal: String = chars.next().map(|c| c.to_lowercase().chain(chars).collect()).unwrap_or_default();
    let Some((_, opener)) = KINDS.iter().find(|(name, _)| *name == normal) else { return err(format!("unknown dialog kind `{kind}`")) };
    match opener(app, ctx, p) {
        Ok(id) => ok(json!({"dialog": id.value().to_string()})),
        Err(e) => err(e),
    }
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, p: &Value) -> Reply {
    let Some(field) = p.get("field").and_then(Value::as_str) else { return err("need `dialog` and `field`") };
    if host(app).open_dialogs().iter().any(|d| d.parent == Some(id)) {
        return err("confirm or cancel the dialog open over it first");
    }
    let value = p.get("value").cloned().unwrap_or(Value::Null);
    // An adjustment dialog's address (`target`, `layer`, `document`) is not one of its fields: it retargets the dialog.
    if matches!(field, "target" | "layer" | "document") && app.adjust_open.as_ref().is_some_and(|open| open.id == id) {
        return if crate::adjust_dialog::apply_params(app, id, &json!({ field: value })) {
            ok(Value::Null)
        } else {
            err(format!("the dialog refused `{field}`"))
        };
    }
    // An adjustment dialog lists the command's parameters beside the host's own fields (Preview, the picker, the shown
    // channel, the clipping display): a set of a parameter is an edit of the parameters, read into the dialog's value
    // as the engine reads them.
    if !matches!(field, "preview" | "picker" | "channel" | "clipping")
        && let Some(mut params) = app.adjust_open.as_ref().filter(|open| open.id == id).and_then(|_| crate::adjust_dialog::open_params(app))
        && params.get(field).is_some()
    {
        params[field] = value;
        if !crate::adjust_dialog::apply_params(app, id, &params) {
            return err(format!("the dialog refused `{field}`"));
        }
        crate::dialogs::take_results(app, ctx);
        return ok(Value::Null);
    }
    // Layer Style's `selected`, `p:blendingOptions` and `p:<effect id>` edit its draft beside the framework's fields (#26501).
    if let Some(result) = crate::layer_style::control_fields::set(app, id, field, &value) {
        if let Err(e) = result {
            return err(e);
        }
        crate::dialogs::take_results(app, ctx);
        return ok(Value::Null);
    }
    // Preferences takes no value `prefs.set` would refuse: its OK could not save it (#26500).
    if field == "values"
        && key_of(app, id).as_deref() == Some("preferences")
        && let Err(e) = crate::prefs_ui::check_values(app, &value)
    {
        return err(e);
    }
    if let Err(e) = apply_field(app, ctx, id, field, value) {
        return err(e);
    }
    crate::dialogs::take_results(app, ctx);
    ok(Value::Null)
}

fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, p: &Value) -> Reply {
    let choice = p.get("choice").and_then(Value::as_str);
    if let Some(choice) = choice {
        for (field, value) in map_request(app, id, "choice", json!(choice)) {
            if let Err(e) = app.framework.dialogs.set_json_field(ctx, id, &field, value) {
                return err(e);
            }
        }
    }
    // The unsaved-changes prompt answers Save when no choice is named.
    let judged = choice.unwrap_or("save");
    // A Save writes the document back, so it is judged as `file.save` before the question closes.
    if is_save_answer(app, id)
        && let Err(error) = crate::discard_ui::authorize_save(app, true)
    {
        return super::control_error(error);
    }
    // OK on New Workspace… with a saved workspace's name only asks: Yes on the question is judged as the save. While
    // another question is open it could not ask, so the dialog stays.
    let replaces = key_of(app, id).as_deref() == Some("workspace.new")
        && fields_of(app, id)["name"].as_str().is_some_and(|name| crate::workspace_ui::replaces_saved(app, name));
    if replaces && crate::dialogs::alerts::prompt_open(app) {
        return err(tl!("Answer the open question first."));
    }
    if !replaces
        && let Some((command, params)) = command_of(app, id, judged)
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(&command, &params)
    {
        return super::control_error(error);
    }
    // OK on the Warp Grid question applies its grid when it is answered: a warp edited since it was asked leaves the
    // question open with the refusal as the reply, as a command that fails does. So does Yes on the Layer Comps
    // question for a document that changed. Yes on the delete question does the same once its workspace is the current
    // one or deleted.
    if !answers_cancel(app, id)
        && let Some(refusal) = crate::dialogs::warp_grid_prompt::refusal(app, id)
            .or_else(|| crate::dialogs::delete_layer_comp_prompt::refusal(app, id))
            .or_else(|| crate::workspace_ui::delete_question_refusal(app, id))
    {
        return err(refusal);
    }
    // OK on Delete Workspace… asks first. With another question open it could not, so the dialog stays.
    let delete_workspace = key_of(app, id).is_some_and(|key| key == "workspace.delete");
    if delete_workspace && crate::dialogs::alerts::prompt_open(app) {
        return err(tl!("Answer the open question first."));
    }
    // Its choice can have been deleted or made current since; then no question would open.
    if delete_workspace
        && let Some(name) = fields_of(app, id)["name"].as_str().filter(|name| !name.is_empty())
        && let Some(refusal) = crate::workspace_ui::delete_choice_refusal(app, name)
    {
        return err(refusal);
    }
    // No on that question opens Delete Workspace… again.
    let asks_delete = is_prompt::<crate::workspace_ui::DeleteAsk>(app, id);
    let declines_delete = asks_delete && answers_cancel(app, id);
    // OK on a vector mask's Trash prompt over a layer with Lock All is refused by the command it runs: the prompt stays
    // open with the refusal as the reply, instead of closing on an OK that deleted nothing (#30653).
    if !answers_cancel(app, id)
        && let Some(refusal) = crate::dialogs::mask_trash_prompt::refusal(app, id)
    {
        return err(refusal);
    }
    // Yes on a Delete Styles question deletes only the styles it asked about: styles renamed or made again since leave
    // the question open with the refusal as the reply, and nothing is kept of a ticked "Don't show again".
    if !answers_cancel(app, id)
        && let Some(refusal) = crate::dialogs::delete_text_styles_prompt::refusal(app, id)
    {
        return err(refusal);
    }
    // ... and the delete command it runs is judged as when sent directly, so a denied deletion is the reply's error too.
    if !answers_cancel(app, id)
        && let Err(error) = crate::dialogs::delete_text_styles_prompt::authorize(app, id)
    {
        return super::control_error(error);
    }
    // Preferences writes its changes as Apply does before it closes, so a change the engine refuses is the reply's error
    // and the window stays open with it, instead of an OK that saved nothing (#26500). A window with a dialog open over
    // it cannot close, so it writes nothing either.
    if key_of(app, id).as_deref() == Some("preferences") {
        if host(app).open_dialogs().iter().any(|d| d.parent == Some(id)) {
            return err("confirm or cancel the dialog open over Preferences first");
        }
        if let Err(e) = crate::prefs_ui::apply_window(app) {
            return err(e);
        }
    }
    // The unsaved-changes prompt answers with what is left to answer: whether another prompt or a file dialog is open.
    let unsaved = is_unsaved(app, id);
    // Custom Grid Size over an edited grid hands its answer on to the Warp Grid question: the reply names it.
    let sizes_grid = key_of(app, id).is_some_and(|key| crate::transform_tool::owns_custom_grid(&key));
    // Load Default Type Styles asks about one kind after the other, then loads: the reply names the next question or gives
    // the load's refusal.
    let asks_styles = crate::dialogs::alerts::prompt_tagged::<crate::dialogs::type_styles_clash_prompt::StylesClash>(app) == Some(id);
    // Justification's OK runs `type.setStyle` after the dialog closed: an error of the engine that the dialog's checks
    // could not foresee (a value it rejects) is the reply's error, as for the styles question.
    let reports = asks_styles || key_of(app, id).is_some_and(|key| crate::type_tool::justification_dialog::owns(&key));
    let declines_replace = is_prompt::<crate::workspace_ui::ReplaceAsk>(app, id) && answers_cancel(app, id);
    // Yes on the replace or the delete question was judged above (`command_of`), so its answer is not judged again as
    // synthetic input.
    let already_judged = (is_prompt::<crate::workspace_ui::ReplaceAsk>(app, id) && !declines_replace) || (asks_delete && !declines_delete);
    // Convert to Profile's smart object question: a confirm that opens it, answers it or is refused replies with that.
    let asking = crate::dialogs::alerts::prompt_tagged::<crate::dialogs::convert_profile_smart_alert::ConvertSmartAsk>(app);
    app.convert_smart_reply = None;
    super::run_waiting_command(app, wait_param(p), |app| {
        // An Image › Mode question converts before it closes, so a conversion refused before it starts is the reply's error
        // with the question still open (one that fails inside its background job is reported after the question closed),
        // and Grayscale's next question is named by the reply.
        let fields = fields_of(app, id);
        if let Some(answered) = crate::dialogs::mode_change_vibrance::control_answer(app, id, &fields) {
            if let Some(result) = answered? {
                app.framework.dialogs.cancel_by_id(ctx, id);
                crate::dialogs::take_results(app, ctx);
                return Ok(result);
            }
            crate::dialogs::confirm(app, ctx, id).map_err(photocraft_engine::EngineError::Other)?;
            return Ok(crate::dialogs::mode_change_vibrance::open_question(app).map_or(Value::Null, crate::menus::dialog_reply));
        }
        if reports {
            app.ui.status_error = false;
        }
        let from_input = app.automation_input;
        app.automation_input = from_input && !already_judged;
        let confirmed = crate::dialogs::confirm(app, ctx, id);
        app.automation_input = from_input;
        confirmed.map_err(|message| crate::file_info_ui::take_control_refusal(app, id).unwrap_or(photocraft_engine::EngineError::Other(message)))?;
        if let Some(outcome) = crate::dialogs::convert_profile_smart_alert::reply(app, asking) {
            return outcome.map_err(photocraft_engine::EngineError::Other);
        }
        if reports && app.ui.status_error {
            return Err(photocraft_engine::EngineError::Other(app.ui.status.clone()));
        }
        let opened = if asks_styles {
            crate::dialogs::alerts::prompt_tagged::<crate::dialogs::type_styles_clash_prompt::StylesClash>(app)
        } else if replaces {
            crate::dialogs::alerts::prompt_tagged::<crate::workspace_ui::ReplaceAsk>(app)
        } else if declines_replace {
            new_workspace(app)
        } else if delete_workspace {
            crate::dialogs::alerts::prompt_tagged::<crate::workspace_ui::DeleteAsk>(app)
        } else if declines_delete {
            delete_workspace_dialog(app)
        } else {
            sizes_grid.then(|| crate::dialogs::alerts::prompt_tagged::<crate::dialogs::warp_grid_prompt::WarpGridAsk>(app)).flatten()
        };
        Ok(match opened {
            _ if unsaved => json!({"open": app.discard.is_some(), "fileDialog": app.file_dialog_open()}),
            opened => opened_reply(opened),
        })
    })
}

/// `{dialog}` naming the dialog an answer opened, else null.
fn opened_reply(opened: Option<DialogId>) -> Value {
    opened.map_or(Value::Null, |opened| json!({"dialog": opened.value().to_string()}))
}

/// What No on the delete question opened: Delete Workspace… again, or the message that there is nothing left to delete.
fn delete_workspace_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let host = host(app);
    let dialog = host.get::<craft::ui::patterns::dock::HostedDeleteWorkspace<String>>().map(craft::ui::dialog::StackDialog::id);
    dialog.or_else(|| host.get::<craft::ui::dialog::HostedAlert>().map(craft::ui::dialog::StackDialog::id))
}

/// The open New Workspace… dialog, which No on its replace question opens again.
fn new_workspace(app: &PhotocraftApp) -> Option<DialogId> {
    host(app).get::<craft::ui::patterns::dock::HostedNewWorkspace<String>>().map(craft::ui::dialog::StackDialog::id)
}

fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) -> Reply {
    // Cancel on either workspace question answers No, which opens the dialog that asked it again.
    let declines_delete = is_prompt::<crate::workspace_ui::DeleteAsk>(app, id);
    let declines_replace = is_prompt::<crate::workspace_ui::ReplaceAsk>(app, id);
    // A refusal an earlier Escape left is not this reply's.
    crate::variables_ui::take_control_refusal(app);
    let cancelled = crate::dialogs::cancel(app, ctx, id).and_then(|()| crate::variables_ui::take_control_refusal(app).map_or(Ok(()), Err));
    let opened = if declines_delete {
        delete_workspace_dialog(app)
    } else if declines_replace {
        new_workspace(app)
    } else {
        None
    };
    Reply::from_result(cancelled.map(|()| opened_reply(opened)))
}

fn apply(app: &mut PhotocraftApp, id: DialogId) -> Reply {
    if key_of(app, id).as_deref() == Some("preferences") {
        return Reply::from_result(crate::prefs_ui::apply_window(app));
    }
    err("`ui.dialog.apply` is for Preferences; use `ui.dialog.confirm`")
}

// ---- hosted workspaces ----

/// A hosted workspace's `describe(app)`.
type DescribeFn = fn(&PhotocraftApp) -> Option<Value>;

/// The `describe(app)` of each hosted workspace, by its dialog key (L-21). Facts that live in app data stay in the
/// module's adapter; this table only merges them into the workspace's `json_fields`.
const DESCRIBE: &[(&str, DescribeFn)] = &[
    ("select.selectAndMask", crate::select_mask_ui::describe),
    ("edit.contentAwareFill", crate::caf_ui::describe),
    ("filter.liquify", crate::liquify_ui::describe),
    ("filter.filterGallery", crate::gallery_ui::describe),
    (photocraft_engine::lens_cmds::WIDE, crate::wide_angle_ui::describe),
    ("filter.vanishingPoint", crate::vp_ui::describe),
    ("filter.cameraRaw", |app| Some(crate::camera_raw_ui::describe(app))),
];

fn workspace_reply(app: &PhotocraftApp, key: &str, id: DialogId) -> Value {
    let mut reply = fields_of(app, id);
    if !reply.is_object() {
        reply = json!({});
    }
    let facts = DESCRIBE.iter().find(|(k, _)| *k == key).and_then(|(_, describe)| describe(app));
    if let (Some(map), Some(Value::Object(facts))) = (reply.as_object_mut(), facts) {
        map.extend(facts);
    }
    reply
}

/// Runs the preview jobs of the open workspace to completion, then one pass of results, so the request's reply
/// shows the finished preview.
fn wait_preview(app: &mut PhotocraftApp, ctx: &egui::Context) {
    /// How long a request waits for the jobs on the framework's lanes.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(30);
    craft::ui::runtime::pending::finish_jobs(ctx, WAIT);
    crate::dialogs::take_results(app, ctx);
}

fn apply_field(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    for (field, value) in map_request(app, id, field, value) {
        crate::gallery_ui::keeping_patterns(app, id, &field, |app| app.framework.dialogs.set_json_field(ctx, id, &field, value))?;
    }
    Ok(())
}

/// A `{ui:{…}}` request on the open hosted workspace `key`: the keys apply in order with `commit` and `cancel` last (a
/// JSON object keeps no order of its own), each key is applied or refused on its own (the error names every refused key; the others stay
/// applied), and the reply is the workspace's fields with its `describe` facts.
pub(crate) fn workspace_ui(app: &mut PhotocraftApp, ctx: &egui::Context, key: &str, ui: &Value) -> Result<Value, String> {
    let Some(id) = host(app).open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(key)).map(|d| d.id) else {
        return Err(format!("`{key}` is not open"));
    };
    let Some(request) = ui.as_object() else { return Err("`ui` must be an object".into()) };
    let mut committed = None;
    // Each key is applied or refused on its own: a refused key leaves its own value, the keys after it still apply and
    // the reply names every refusal.
    let mut refusals = Vec::new();
    let (ends, edits): (Vec<_>, Vec<_>) = request.iter().partition(|(name, _)| matches!(name.as_str(), "commit" | "cancel"));
    for (name, value) in edits.into_iter().chain(ends) {
        let step = match name.as_str() {
            "commit" if value.as_bool() != Some(false) => {
                committed = Some(workspace_reply(app, key, id));
                crate::dialogs::confirm(app, ctx, id)
            }
            "cancel" if value.as_bool() != Some(false) => {
                // The edits of this request reach their family while the workspace is open; a cancel removes it.
                crate::dialogs::take_results(app, ctx);
                crate::dialogs::cancel(app, ctx, id)
            }
            "waitPreview" => {
                wait_preview(app, ctx);
                Ok(())
            }
            "set" if value.is_object() => {
                for (field, value) in value.as_object().into_iter().flatten() {
                    if let Err(e) = apply_field(app, ctx, id, field, value.clone()) {
                        refusals.push(format!("`{field}`: {e}"));
                    }
                }
                Ok(())
            }
            "commit" | "cancel" => Ok(()),
            field => apply_field(app, ctx, id, field, value.clone()),
        };
        if let Err(e) = step {
            refusals.push(format!("`{name}`: {e}"));
        }
    }
    crate::dialogs::take_results(app, ctx);
    if !refusals.is_empty() {
        return Err(refusals.join("; "));
    }
    Ok(match committed {
        Some(result) => json!({"committed": true, "result": result}),
        None => workspace_reply(app, key, id),
    })
}
