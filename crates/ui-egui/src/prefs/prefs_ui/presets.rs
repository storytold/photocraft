//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::ui::contract::{Bind, Entry, SelectMode};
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

/// The footer buttons of `kind`: for Brushes Load… imports brushes (.abr); for Contours Load… appends the contours of
/// an `.shc` file and Save Set… writes the selected contours to one (#26030).
fn actions_for(kind: &str) -> Vec<(Label, Option<Label>)> {
    match kind {
        "brushes" => vec![(tl!("Load…").into(), Some(tl!("Import brushes (.abr)").into()))],
        "contours" => vec![(tl!("Load…").into(), None), (tl!("Save Set…").into(), None)],
        _ => Vec::new(),
    }
}

/// The index of Contours' Save Set… in [`actions_for`]: it acts on the selected contours, so it is greyed without one.
const SAVE_SET: usize = 1;

/// Sets the footer of `kind` on `manager`: its buttons, and for Contours a list that selects several presets with
/// Save Set… greyed while none is selected.
fn set_actions(manager: &mut Manager, kind: &str) {
    manager.actions(actions_for(kind));
    let contours = kind == "contours";
    manager.select(if contours { SelectMode::Multi } else { SelectMode::Single });
    manager.selection_actions(if contours { vec![SAVE_SET] } else { Vec::new() });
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

/// Opens the Preset Manager, on Contours every time.
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.names(load_names(app, "contours"));
    set_actions(&mut manager, "contours");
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
    // The selected rows, read before the events and the new names below change the rows they index.
    let selected = manager.selected();
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Contours' Save Set… names the selected rows as they were shown, before this pass's events.
    let set: Vec<String> = if kind == "contours" && !kind_changed && taken.actions.contains(&SAVE_SET) {
        let rows = load_names(app, &kind);
        selected.iter().filter_map(|at| rows.get(*at).cloned()).collect()
    } else {
        Vec::new()
    };
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    if !kind_changed {
        for event in taken.events {
            run_event(app, &kind, event);
        }
    }
    match kind.as_str() {
        // Load… is Brushes' first and only action.
        "brushes" if taken.actions.contains(&0) => {
            let _ = app.open_dialog_file();
        }
        "contours" if !kind_changed => {
            if taken.actions.contains(&0) {
                let r = load_contours(app);
                report(app, r);
            }
            if taken.actions.contains(&SAVE_SET) {
                let r = save_contour_set(app, set);
                report(app, r);
            }
        }
        _ => {}
    }
    refresh_names(app, kind_changed.then_some(kind.as_str()));
}

/// Gives the open manager its kind's names as they are now, and with `new_kind` that kind's footer.
fn refresh_names(app: &mut PhotocraftApp, new_kind: Option<&str>) {
    let Some(kind) = app.framework.dialogs.get_mut::<Manager>().map(|manager| manager.kind().clone()) else { return };
    let names = load_names(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.names(names);
        if let Some(kind) = new_kind {
            set_actions(manager, kind);
        }
    }
}

/// Contours › Load…: a Load dialog for one `.shc` file, whose contours are appended to the user's, names already taken
/// kept as numbered copies (`layer.layerStyle.contours.load`, append). A damaged file is an error and changes nothing.
fn load_contours(app: &mut PhotocraftApp) -> Result<Value, String> {
    let start = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    app.pick_file_bytes_titled(&["shc"], start, Some(tl!("Load")), Some(tl!("Contours (*.SHC)")), None, |app, name, bytes| {
        let mut p = crate::swatches_ui::source(&name, &bytes);
        p["mode"] = json!("append");
        let r = app.run("layer.layerStyle.contours.load", p)?;
        refresh_names(app, None);
        let template = "Loaded contours from {file}";
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!(template), &[("file", &crate::file_open::display_name(&name))]);
        Ok(r)
    })
}

/// Contours › Save Set…: the contours named `names` (the selected rows) written to an `.shc` file the user names,
/// proposed as `Untitled Contours.shc` (`layer.layerStyle.contours.save` with `names`).
fn save_contour_set(app: &mut PhotocraftApp, names: Vec<String>) -> Result<Value, String> {
    if names.is_empty() {
        return Err(tl!("Select the contours to save").to_string());
    }
    let r = app.run("layer.layerStyle.contours.save", json!({"names": names}))?;
    let bytes = r["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the export returned no data")?;
    app.pick_save("Untitled Contours.shc", move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let template = "Saved contours to {file}";
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!(template), &[("file", &crate::file_open::display_name(&path))]);
        Ok(json!({"path": path}))
    })
}

/// Shows a failed file action in the status bar; a cancelled dialog is not a failure.
fn report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = e;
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
#[path = "preset_manager_contour_files_tests.rs"]
mod preset_manager_contour_files_tests;
