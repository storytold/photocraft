//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::ui::contract::{Bind, Entry, SelectMode};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent};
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

/// Opens the Preset Manager on Brushes. Shift+click selects a range from the anchor and Ctrl+click toggles one preset,
/// so Delete acts on several at once (#26026).
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "brushes".to_string());
    manager.select(SelectMode::Multi);
    manager.names(load_names(app, "brushes"));
    manager.actions(actions_for("brushes"));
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
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    let mut deleted = Vec::new();
    if !kind_changed {
        for event in taken.events {
            match event {
                PresetEvent::Delete(index) => deleted.push(index),
                event => run_event(app, &kind, event),
            }
        }
    }
    // Delete with several presets selected reports each of them in one pass. They go from the last, so each delete
    // leaves the indices before it in place and exactly the selected presets go (#26026).
    deleted.sort_unstable_by(|a, b| b.cmp(a));
    deleted.dedup();
    let any_deleted = !deleted.is_empty();
    for index in deleted {
        run_event(app, &kind, PresetEvent::Delete(index));
    }
    // Load… is the first and only action, offered for Brushes.
    if taken.actions.contains(&0) {
        let _ = app.open_dialog_file();
    }
    let names = load_names(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
        if any_deleted {
            manager.clear_selection();
        }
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
#[path = "preset_manager_multi_select_tests.rs"]
mod preset_manager_multi_select_tests;
