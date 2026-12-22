//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::ui::contract::{Bind, Entry};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent};
use craft::ui::runtime::env::Label;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params::ParamFamily;
use crate::panels::preset_browser;

/// The Preset Manager: the preset kind picked by its id, and the preset by its index in that kind's list.
type Manager = HostedPresetManager<String>;

/// The command and dialog key of Export/Import Presets.
const IO: &str = "edit.presets.exportImportPresets";

/// The kinds the manager lists, with their ids in `edit.presets.presetManager`. Brushes, custom shapes and patterns
/// are managed in their own panels.
fn kinds() -> Vec<Entry<String>> {
    vec![Entry::new("contours".to_string(), tl!("Contours")), Entry::new("tools".to_string(), tl!("Tools"))]
}

/// The footer buttons of `kind`: Load… imports Photoshop brushes (.abr), so only Brushes has it.
fn actions_for(kind: &str) -> Vec<(Label, Option<Label>)> {
    if kind == "brushes" { vec![(tl!("Load…").into(), Some(tl!("Import brushes (.abr)").into()))] } else { Vec::new() }
}

/// The names of `kind`'s presets, in order (the manager keys each by its index).
fn load_names(app: &mut PhotocraftApp, kind: &str) -> Vec<String> {
    app.session
        .execute("edit.presets.presetManager", json!({"kind": kind}))
        .ok()
        .and_then(|v| v.get(kind).cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
}

/// The commands of the row menu's entries (#26036).
const NEW: &str = "new";
const RENAME: &str = "rename";
const DELETE: &str = "delete";
const CONVERT: &str = "convertToBrushPreset";

/// The row menu of `kind`'s presets, as the reference application shows it: New… and Convert to Brush Preset greyed.
/// Empty keeps the standard menu, for the kinds whose menu was not measured.
fn row_items_for(kind: &str) -> Vec<Entry<String>> {
    match kind {
        "tools" => vec![
            Entry::new(NEW.to_string(), tl!("New Tool Preset…")).enabled(false),
            Entry::new(RENAME.to_string(), tl!("Rename Tool Preset…")),
            Entry::new(DELETE.to_string(), tl!("Delete Tool Preset")),
            Entry::separator(),
            Entry::new(CONVERT.to_string(), tl!("Convert to Brush Preset")).enabled(false),
        ],
        "contours" => vec![
            Entry::new(NEW.to_string(), tl!("New Contour…")).enabled(false),
            Entry::new(RENAME.to_string(), tl!("Rename Contour…")),
            Entry::new(DELETE.to_string(), tl!("Delete Contour")),
        ],
        _ => Vec::new(),
    }
}

/// Opens the Preset Manager, on Contours every time.
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.names(load_names(app, "contours"));
    manager.actions(actions_for("contours"));
    manager.row_items(row_items_for("contours"));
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
/// The name dialog of the row menu's Rename… also answers here: OK renames the preset it opened on.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily { check: Some(check_name), ..ParamFamily::new(|key| key == IO || key == NAME, run_family) };

/// The key of the name dialog the row menu's Rename… opens.
const NAME: &str = "edit.presets.presetManager.name";

fn run_family(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    if result.key == NAME { run_name(app, &result) } else { run_io(app, ctx, result) }
}

fn take_manager(app: &mut PhotocraftApp) {
    let Some(manager) = app.framework.dialogs.get_mut::<Manager>() else { return };
    let taken = manager.take();
    let shown = manager.kind().clone();
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    if !kind_changed {
        for event in taken.events {
            match event {
                PresetEvent::Menu { target, command, .. } => run_menu(app, &kind, target, &command),
                event => run_event(app, &kind, event),
            }
        }
    }
    // Load… is the first and only action, offered for Brushes.
    if taken.actions.contains(&0) {
        let _ = app.open_dialog_file();
    }
    let names = load_names(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
        if kind_changed {
            manager.actions(actions_for(&kind));
            manager.row_items(row_items_for(&kind));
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
    // A tool preset's names before the edit: the Tool Presets panel keeps its selection by name.
    let tools_before = (kind == "tools").then(|| tool_preset_names(app));
    let at = request["index"].as_u64().and_then(|at| usize::try_from(at).ok());
    match app.run("edit.presets.presetManager", request) {
        Ok(_) => {
            if let Some(chosen) = chosen {
                preset_browser::keep_chosen_shapes(app, chosen);
            }
            if let (Some(before), Some(at)) = (tools_before, at) {
                follow_tool_preset_selection(app, &before, at, deleted.is_some());
            }
        }
        Err(error) => app.ui.status = error,
    }
}

/// The names of the tool presets, in the Tool Presets panel's order.
fn tool_preset_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

/// After the Preset Manager renamed or deleted the tool preset at `at` of `before`, the Tool Presets panel's selection
/// follows it as after the panel's own rename or delete: a rename moves it to the stored name (the one name the list
/// did not have), a delete clears it.
fn follow_tool_preset_selection(app: &mut PhotocraftApp, before: &[String], at: usize, deleted: bool) {
    let id = preset_browser::TOOL_PRESETS.id;
    if before.get(at).is_none_or(|name| app.ui.presets_ui.selected.get(id) != Some(name)) {
        return;
    }
    if deleted {
        app.ui.presets_ui.selected.remove(id);
    } else if let Some(renamed) = tool_preset_names(app).into_iter().find(|name| !before.contains(name)) {
        app.ui.presets_ui.selected.insert(id.into(), renamed);
    }
}

/// A row menu entry chosen on `kind`'s preset at `index`: Rename… opens the kind's name dialog, Delete deletes at once.
/// New… and Convert to Brush Preset are greyed and do nothing.
fn run_menu(app: &mut PhotocraftApp, kind: &str, index: usize, command: &str) {
    match command {
        RENAME => open_name(app, kind, index),
        DELETE => run_event(app, kind, PresetEvent::Delete(index)),
        _ => {}
    }
}

/// The name dialog over `kind`'s preset at `index`, titled for the kind, its current name selected.
fn open_name(app: &mut PhotocraftApp, kind: &str, index: usize) {
    let Some(current) = load_names(app, kind).get(index).cloned() else { return };
    let title = if kind == "tools" { tl!("Tool Preset Name") } else { tl!("Contour Name") };
    let start = current.clone();
    let captured = json!({"kind": kind, "index": index, "name": current});
    crate::dialogs::params::open_param_unsaved(app, NAME, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(start.clone())).select_on_focus()];
        ParamDialog::command(NAME, title, rows).values(Bind::bound(fields))
    });
}

/// Keeps the name dialog open on an empty or blank name.
fn check_name(_: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.key != NAME || result.fields.text("name").is_some_and(|name| !name.trim().is_empty()) {
        return Ok(());
    }
    Err(Label::from(tl!("Enter a name.").to_owned()))
}

/// OK in the name dialog: renames the preset it opened on, unless that place now holds another preset, and the open
/// manager lists the new name.
fn run_name(app: &mut PhotocraftApp, result: &ParamResult) {
    let captured = crate::dialogs::params::captured(app, NAME);
    let (Some(kind), Some(index), Some(name)) = (
        captured["kind"].as_str().map(str::to_owned),
        captured["index"].as_u64().and_then(|index| usize::try_from(index).ok()),
        captured["name"].as_str().map(str::to_owned),
    ) else {
        return;
    };
    if load_names(app, &kind).get(index) != Some(&name) {
        return;
    }
    let text = result.fields.text("name").unwrap_or_default().to_owned();
    run_event(app, &kind, PresetEvent::rename(index, text));
    let Some(shown) = app.framework.dialogs.get::<Manager>().map(|manager| manager.kind().clone()) else { return };
    let names = load_names(app, &shown);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
    }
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
#[path = "preset_manager_context_menu_tests.rs"]
mod preset_manager_context_menu_tests;
