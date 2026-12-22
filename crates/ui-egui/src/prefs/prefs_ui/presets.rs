//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::behavior::IconId;
use craft::ui::contract::{Bind, Entry};
use craft::ui::dialog::{Alert, DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetManagerEdit};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params::ParamFamily;
use crate::panels::preset_browser;

/// The Preset Manager: the preset kind picked by its id, and the preset by its index in that kind's list.
type Manager = HostedPresetManager<String>;

/// The command and dialog key of Export/Import Presets.
const IO: &str = "edit.presets.exportImportPresets";

/// The kinds the manager lists, with their ids in `edit.presets.presetManager`.
fn kinds() -> Vec<Entry<String>> {
    vec![
        Entry::new("brushes".to_string(), tl!("Brushes")),
        Entry::new("customShapes".to_string(), tl!("Custom Shapes")),
        Entry::new("patterns".to_string(), tl!("Patterns")),
    ]
}

/// The command and dialog key of the name dialog Rename… opens.
const NAME: &str = "presetManager.name";

/// The longest preset name Rename… keeps, in characters.
const NAME_MAX_CHARS: usize = 240;

/// The host's buttons of `kind`, before Save Set…: Load… imports Photoshop brushes (.abr) for Brushes; the other kinds
/// show it too and say that loading them is not supported yet.
fn actions_for(kind: &str) -> Vec<(Label, Option<Label>)> {
    let tooltip = (kind == "brushes").then(|| tl!("Import brushes (.abr)").into());
    vec![(tl!("Load…").into(), tooltip)]
}

/// The host's buttons that act on the selected presets, after Load…: Save Set….
fn item_actions() -> Vec<(Label, Option<Label>)> {
    vec![(tl!("Save Set…").into(), None)]
}

/// The index of Load… and of Save Set… in what the manager reports (`item_actions` count on from `actions_for`).
const LOAD: usize = 0;
const SAVE_SET: usize = 1;

/// The names of `kind`'s presets, in order (the manager keys each by its index).
fn load_names(app: &mut PhotocraftApp, kind: &str) -> Vec<String> {
    app.session
        .execute("edit.presets.presetManager", json!({"kind": kind}))
        .ok()
        .and_then(|v| v.get(kind).cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
}

/// Opens the Preset Manager on Brushes.
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "brushes".to_string());
    manager.names(load_names(app, "brushes"));
    manager.actions(actions_for("brushes"));
    manager.item_actions(item_actions());
    manager.edit_buttons(true);
    app.framework.dialogs.open(manager)
}

/// The rows of Export/Import Presets.
fn io_params() -> Vec<Param> {
    vec![
        Param::new(
            "action",
            tl!("Action"),
            ParamKind::radio(
                vec![("export".to_string(), tl!("Export Presets").into()), ("import".to_string(), tl!("Import Presets").into())],
                Some("export".to_string()),
            ),
        ),
        Param::new("brushes", tl!("Brushes"), ParamKind::bool(true)),
        Param::new("customShapes", tl!("Custom Shapes"), ParamKind::bool(true)),
        Param::new("tools", tl!("Tool Presets"), ParamKind::bool(true)),
    ]
}

/// Opens Export/Import Presets, set to export everything.
pub(crate) fn open_io(app: &mut PhotocraftApp) -> DialogId {
    let fields = DialogFields::from_pairs([
        ("action", FieldValue::Text("export".into())),
        ("brushes", FieldValue::Bool(true)),
        ("customShapes", FieldValue::Bool(true)),
        ("tools", FieldValue::Bool(true)),
    ]);
    let dialog = HostedParamDialog::command(app.ctx(), IO, fields, |fields| {
        ParamDialog::command(IO, tl!("Export/Import Presets"), io_params()).values(Bind::bound(fields))
    });
    app.framework.dialogs.open(dialog)
}

/// Reads what the preset dialogs did since the last pass and runs it.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    take_manager(app);
}

/// Export/Import Presets as a family of the parameter dialogs: OK runs the export or import.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily::new(|key| key == IO, run_io);

fn take_manager(app: &mut PhotocraftApp) {
    let Some(manager) = app.framework.dialogs.get_mut::<Manager>() else { return };
    let taken = manager.take();
    let shown = manager.kind().clone();
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() && taken.edits.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    if !kind_changed {
        for event in taken.events {
            run_event(app, &kind, event);
        }
    }
    // Rename… and Delete act on the presets selected at the press; a pass that changed the kind pressed them on the old
    // list's presets.
    if !kind_changed {
        for edit in taken.edits {
            run_edit(app, &kind, edit);
        }
    }
    if taken.actions.contains(&LOAD) {
        if kind == "brushes" {
            let _ = app.open_dialog_file();
        } else {
            crate::dialogs::alerts::report_error(app, tl!("Loading presets of this type is not supported yet."));
        }
    }
    if taken.actions.contains(&SAVE_SET) {
        crate::dialogs::alerts::report_error(app, tl!("Saving a set of presets is not supported yet."));
    }
    let names = load_names(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
        if kind_changed {
            manager.actions(actions_for(&kind));
        }
    }
}

/// Runs a Preset Manager row's rename or delete of `kind`'s preset at the event's index. For a custom shape, the Shapes
/// panel's selection and the Custom Shape tool's shape stay on their shapes, as after the panel's own rename or delete
/// (#14291).
pub(crate) fn run_event(app: &mut PhotocraftApp, kind: &str, event: PresetEvent<usize>) {
    let (request, deleted) = match event {
        PresetEvent::Rename { key, text, .. } => (json!({"action": "rename", "kind": kind, "index": key, "newName": text}), None),
        PresetEvent::Delete(key) => (json!({"action": "delete", "kind": kind, "index": key}), Some(key)),
        _ => return,
    };
    let chosen = (kind == "customShapes").then(|| preset_browser::shapes_before_manager_edit(app, deleted));
    match app.run("edit.presets.presetManager", request) {
        Ok(_) => {
            if let Some(chosen) = chosen {
                preset_browser::keep_chosen_shapes(app, chosen);
            }
        }
        Err(error) => app.ui.status = error,
    }
}

/// The title of the name dialog for `kind`'s presets.
fn name_title(kind: &str) -> &'static str {
    match kind {
        "tools" => tl!("Tool Preset Name"),
        "contours" => tl!("Contour Name"),
        "customShapes" => tl!("Shape Name"),
        "patterns" => tl!("Pattern Name"),
        _ => tl!("Brush Name"),
    }
}

/// Runs a press of Rename… or Delete on `kind`'s presets at `indices`. Rename… opens the name dialog on the first of
/// them; Delete deletes them all, after the question "Delete the tool preset?" for tool presets.
fn run_edit(app: &mut PhotocraftApp, kind: &str, edit: PresetManagerEdit<usize>) {
    match edit {
        PresetManagerEdit::Rename(indices) => {
            if let Some(&index) = indices.first() {
                open_name(app, kind, index);
            }
        }
        PresetManagerEdit::Delete(indices) if indices.is_empty() => {}
        PresetManagerEdit::Delete(indices) if kind == "tools" => ask_delete(app, kind, indices),
        PresetManagerEdit::Delete(indices) => delete(app, kind, indices),
        _ => {}
    }
}

/// Deletes `kind`'s presets at `indices`, the last first so each index still names its preset.
fn delete(app: &mut PhotocraftApp, kind: &str, mut indices: Vec<usize>) {
    indices.sort_unstable();
    indices.dedup();
    for index in indices.into_iter().rev() {
        run_event(app, kind, PresetEvent::Delete(index));
    }
    refresh_manager(app, kind);
}

/// Shows the manager `kind`'s current names, when it is open on `kind`.
fn refresh_manager(app: &mut PhotocraftApp, kind: &str) {
    if app.framework.dialogs.get::<Manager>().is_none_or(|manager| manager.kind() != kind) {
        return;
    }
    let names = load_names(app, kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
    }
}

/// Tags the question Delete asks before it deletes tool presets: the kind and the presets' indices and names at the
/// press.
struct PendingDelete {
    kind: String,
    indices: Vec<usize>,
    names: Vec<String>,
}

/// Delete on tool presets: asks "Delete the tool preset?", also with several selected.
fn ask_delete(app: &mut PhotocraftApp, kind: &str, indices: Vec<usize>) {
    let names = load_names(app, kind);
    let prompt = StandardPrompt::custom(tl!("Delete the tool preset?").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingDelete { kind: kind.to_owned(), indices, names });
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the presets again."));
    }
}

/// The answer to "Delete the tool preset?": OK deletes the presets, unless the list changed since the press.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingDelete { kind, indices, names }) = answer.take_tag::<PendingDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if load_names(app, &kind) == names {
            delete(app, &kind, indices);
        } else {
            crate::dialogs::alerts::report_error(app, tl!("The presets changed. Select them again to delete them."));
        }
    }
    true
}

/// Rename…: the name dialog over `kind`'s preset at `index`, its current name selected.
fn open_name(app: &mut PhotocraftApp, kind: &str, index: usize) {
    let Some(current) = load_names(app, kind).get(index).cloned() else { return };
    let title = name_title(kind);
    let captured = json!({"kind": kind, "index": index, "name": current});
    crate::dialogs::params::open_param_unsaved(app, NAME, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(current.clone())).select_on_focus().max_chars(NAME_MAX_CHARS).not_remembered()];
        ParamDialog::command(NAME, title, rows).values(Bind::bound(fields)).opens_on_field(true)
    });
}

/// The name dialog of Rename…: OK renames the preset it opened on.
pub(crate) const NAME_FAMILY: ParamFamily = ParamFamily { check: Some(check_name), ..ParamFamily::new(|key| key == NAME, run_name) };

/// What an empty name of `kind`'s preset says, in an alert over the name dialog; `None` for a kind that refuses it
/// without one (Brushes, as Define Brush Preset does).
fn empty_name_alert(kind: &str) -> Option<&'static str> {
    match kind {
        "contours" => Some(tl!("You must specify a name for the contour.")),
        "tools" => Some(tl!("You must specify a name for the tool preset.")),
        "customShapes" => Some(tl!("You must specify a name for the shape.")),
        "patterns" => Some(tl!("You must specify a name for the pattern.")),
        _ => None,
    }
}

/// Keeps the name dialog open on an empty or blank name; the alert, when the kind has one, says why, and the name dialog
/// is still there after it.
fn check_name(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.fields.text("name").is_some_and(|name| !name.trim().is_empty()) {
        return Ok(());
    }
    let captured = crate::dialogs::params::captured(app, NAME);
    let kind = captured["kind"].as_str().unwrap_or_default();
    let Some(message) = empty_name_alert(kind) else { return Err(Label::from(String::new())) };
    crate::dialogs::alerts::show(app, Alert::new(name_title(kind), message.to_owned()));
    Err(Label::from(message.to_owned()))
}

/// The first `NAME_MAX_CHARS` characters of `name`.
fn cut_name(name: &str) -> String {
    name.chars().take(NAME_MAX_CHARS).collect()
}

/// OK in the name dialog: renames the preset it opened on, unless that place now holds another preset.
fn run_name(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = crate::dialogs::params::captured(app, NAME);
    let (Some(kind), Some(index), Some(opened)) = (captured["kind"].as_str(), captured["index"].as_u64(), captured["name"].as_str()) else { return };
    let Ok(index) = usize::try_from(index) else { return };
    if load_names(app, kind).get(index).map(String::as_str) != Some(opened) {
        crate::dialogs::alerts::report_error(app, tl!("The preset changed. Select it again to rename it."));
        return;
    }
    let name = cut_name(result.fields.text("name").unwrap_or_default());
    if name != opened {
        run_event(app, kind, PresetEvent::rename(index, name));
    }
    refresh_manager(app, kind);
}

fn run_io(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    if let Err(error) = confirm_io(app, &result.fields) {
        app.ui.status = error;
    }
}

/// OK on Export/Import Presets.
fn confirm_io(app: &mut PhotocraftApp, f: &DialogFields) -> Result<Value, String> {
    let kinds: Vec<&str> = ["brushes", "customShapes", "tools"].into_iter().filter(|k| f.bool(k).unwrap_or(true)).collect();
    if f.text("action") == Some("import") {
        app.pick_file_bytes(move |app, name, bytes| {
            let text = String::from_utf8(bytes).map_err(|_| format!("{name} is not a preset file"))?;
            app.run("edit.presets.exportImportPresets", json!({"action": "import", "kinds": kinds, "data": text}))
        })
    } else {
        let out = app.run("edit.presets.exportImportPresets", json!({"action": "export", "kinds": kinds}))?;
        let text = serde_json::to_string_pretty(&out["data"]).map_err(|e| e.to_string())?;
        app.pick_save("Presets.pcpresets", move |app, path| {
            let write = app.services.write.as_mut().ok_or("no writer configured")?;
            write(&path, text.as_bytes())?;
            let template = "Exported presets to {path}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("path", &path)]);
            Ok(json!({"path": path}))
        })
    }
}

#[cfg(test)]
#[path = "preset_manager_shape_tests.rs"]
mod preset_manager_shape_tests;

#[cfg(test)]
#[path = "preset_manager_buttons_tests.rs"]
mod preset_manager_buttons_tests;
