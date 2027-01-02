//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::ui::contract::{Bind, Entry, SelectMode};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetRow};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::{Env, Label};
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params::ParamFamily;
use crate::panels::{preset_browser, preset_panels::tool_presets};
use crate::shortcuts;

/// The Preset Manager: the preset kind picked by its id, and the preset by its index in that kind's list.
type Manager = HostedPresetManager<String>;

/// The command and dialog key of Export/Import Presets.
const IO: &str = "edit.presets.exportImportPresets";

/// The kinds the manager lists, with their ids in `edit.presets.presetManager`. Brushes, custom shapes and patterns
/// are managed in their own panels.
fn kinds() -> Vec<Entry<String>> {
    KIND_KEYS.iter().map(|(kind, keys)| Entry::new((*kind).to_string(), kind_label(kind)).shortcut(shortcuts::pretty(keys))).collect()
}

/// The keys that show each kind while the manager is the top dialog.
const KIND_KEYS: [(&str, &str); 2] = [("contours", "Cmd+1"), ("tools", "Cmd+2")];

fn kind_label(kind: &str) -> &'static str {
    if kind == "tools" { tl!("Tools") } else { tl!("Contours") }
}

/// Shows the kind whose keys were pressed, as a pick in the Preset Type list does. The list only shows the keys, so
/// this is the app's half.
fn take_kind_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((id, shown)) = app.framework.dialogs.get::<Manager>().map(|manager| (manager.id(), manager.kind().clone())) else { return };
    if app.top_dialog() != Some(id) {
        return;
    }
    let pressed = KIND_KEYS.iter().find(|(_, keys)| shortcuts::parse(keys).is_some_and(|keys| ctx.input_mut(|i| i.consume_shortcut(&keys))));
    if let Some((kind, _)) = pressed.filter(|(kind, _)| *kind != shown)
        && pick_kind(app, ctx, id, kind)
    {
        // The focus stays where it is, so the change is said.
        announce(ctx, kind_label(kind), Politeness::Polite);
    }
}

/// Picks `kind` in the manager `id`'s Preset Type list; [`take_manager`] then loads its rows.
fn pick_kind(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, kind: &str) -> bool {
    app.framework.dialogs.set_json_field(ctx, id, "kind", json!(kind)).is_ok()
}

/// Shows the tool presets in the Preset Manager that was just opened: the Tool Presets menu's Preset Manager… (#17815).
pub(crate) fn show_tools(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(id) = app.framework.dialogs.get::<Manager>().map(|manager| manager.id())
        && pick_kind(app, ctx, id, "tools")
    {
        take_manager(app);
    }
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

/// The rows of `kind`'s presets, each keyed by its index; a tool preset's shows its tool's icon, as in the Tool Presets
/// panel.
fn load_rows(app: &mut PhotocraftApp, kind: &str) -> Vec<PresetRow<usize>> {
    if kind == "tools" {
        let row = |preset: &ToolPreset| (tool_presets::row_key(&preset.name, 0), preset.tool.clone());
        let presets: Vec<(String, String)> = app.session.presets().tool_presets.iter().map(row).collect();
        let rows = preset_browser::tool_preset_rows(&presets.as_slice(), &Env::of_root(app.ctx()));
        return rows.into_iter().enumerate().map(|(index, row)| row.with_key(index)).collect();
    }
    load_names(app, kind).into_iter().enumerate().map(|(index, name)| PresetRow::item(index, name, 0)).collect()
}

/// Opens the Preset Manager, on Contours every time ([`show_tools`] then turns it to Tools).
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.rows(load_rows(app, "contours"));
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
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_kind_keys(app, ctx);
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
    // Keep the displayed names for Save Set when the library changes outside the manager.
    let save_only = taken.events.is_empty() && taken.actions.iter().all(|&action| action == SAVE_SET);
    let mut set: Vec<(usize, String)> = if kind == "contours" && !kind_changed && taken.actions.contains(&SAVE_SET) {
        let fields = manager.json_fields().unwrap_or_default();
        manager.selected().into_iter().map(|at| fields["rows"][at].as_str().map(|name| (at, name.to_owned()))).collect::<Option<Vec<_>>>().unwrap_or_default()
    } else {
        Vec::new()
    };
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    if !kind_changed && !run_row_events(app, &kind, taken.events, &mut set) {
        return;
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
            if taken.actions.contains(&SAVE_SET) && let Err(e) = save_contour_set(app, set) {
                report(app, Err(e));
                if save_only {
                    // A refresh would clear the selection if another command changed the library.
                    return;
                }
            }
        }
        _ => {}
    }
    refresh_names(app, kind_changed.then_some(kind.as_str()));
}

/// Row events refer to the list shown before this pass. A stale contour list must not edit a different preset.
fn run_row_events(app: &mut PhotocraftApp, kind: &str, events: Vec<PresetEvent<usize>>, set: &mut [(usize, String)]) -> bool {
    if kind == "contours" && events.iter().any(|event| matches!(event, PresetEvent::Delete(_) | PresetEvent::Rename { .. })) {
        let displayed = app.framework.dialogs.get::<Manager>().map(|manager| manager.json_fields().unwrap_or_default()).unwrap_or_default();
        if displayed["rows"] != json!(load_names(app, kind)) {
            report(app, Err(tl!("The presets changed. Select them again.").to_string()));
            refresh_names(app, None);
            return false;
        }
    }
    let save_renames = !set.is_empty() && events.iter().any(|event| matches!(event, PresetEvent::Rename { .. }));
    let mut deletes = Vec::new();
    for event in events {
        match event {
            PresetEvent::Delete(row) if kind == "contours" => deletes.push(row),
            other => run_event(app, kind, other),
        }
    }
    // The engine can add a suffix to a name. Read its actual name before any deletion shifts rows.
    if save_renames {
        let names = load_names(app, kind);
        for (index, name) in set {
            let Some(current) = names.get(*index) else {
                report(app, Err(tl!("The presets changed. Select them again.").to_string()));
                refresh_names(app, None);
                return false;
            };
            name.clone_from(current);
        }
    }
    // A deletion does not change the indices of earlier rows.
    deletes.sort_unstable();
    deletes.dedup();
    for row in deletes.into_iter().rev() {
        run_event(app, kind, PresetEvent::Delete(row));
    }
    true
}

/// Gives the open manager its kind's rows as they are now, and with `new_kind` that kind's footer.
fn refresh_names(app: &mut PhotocraftApp, new_kind: Option<&str>) {
    let Some(kind) = app.framework.dialogs.get_mut::<Manager>().map(|manager| manager.kind().clone()) else { return };
    let rows = load_rows(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.rows(rows);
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
        let message = contour_load_message(&name, &r)?;
        app.ui.status_error = false;
        app.ui.status = message;
        Ok(r)
    })
}

fn contour_load_message(file: &str, result: &Value) -> Result<String, String> {
    let loaded = result["loaded"].as_array().ok_or("the import returned no contour list")?.len();
    let skipped = result["skipped"].as_u64().ok_or("the import returned no skipped count")?;
    if loaded == 0 {
        return Err(tl!("The contour library is full. No contours were loaded.").to_string());
    }
    let file = crate::file_open::display_name(file);
    if skipped == 0 {
        let template = "Loaded contours from {file}";
        return Ok(crate::i18n::fmt(tl!(template), &[("file", &file)]));
    }
    let template = "Contours from {file}: {loaded} loaded, {skipped} skipped.";
    Ok(crate::i18n::fmt(tl!(template), &[("file", &file), ("loaded", &loaded.to_string()), ("skipped", &skipped.to_string())]))
}

/// Contours › Save Set…: the contours named by `set` (the selected rows) written to an `.shc` file the user names,
/// proposed as `Untitled Contours.shc` (`layer.layerStyle.contours.save` with `names`).
fn save_contour_set(app: &mut PhotocraftApp, set: Vec<(usize, String)>) -> Result<Value, String> {
    if set.is_empty() {
        return Err(tl!("Select the contours to save").to_string());
    }
    let names: Vec<_> = set.into_iter().map(|(_, name)| name).collect();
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
    // A tool preset's names before the edit, and the row the Tool Presets panel has selected: the selection follows that row.
    let tools_before = (kind == "tools").then(|| (tool_preset_names(app), selected_tool_row(app)));
    let at = request["index"].as_u64().and_then(|at| usize::try_from(at).ok());
    match app.run("edit.presets.presetManager", request) {
        Ok(_) => {
            if let Some(chosen) = chosen {
                preset_browser::keep_chosen_shapes(app, chosen);
            }
            if let (Some((before, selected)), Some(at)) = (tools_before, at) {
                follow_tool_preset_selection(app, &before, selected, at, deleted.is_some());
            }
        }
        Err(error) => app.ui.status = error,
    }
}

/// The names of the tool presets, in the Tool Presets panel's order.
fn tool_preset_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.presets().tool_presets.iter().map(|preset| preset.name.clone()).collect()
}

/// The row the Tool Presets panel has selected, with its place in the list.
fn selected_tool_row(app: &PhotocraftApp) -> Option<(usize, ToolPreset)> {
    let key = app.ui.presets_ui.selected.get(preset_browser::TOOL_PRESETS.id)?;
    let at = tool_presets::row_index(app, key)?;
    Some((at, app.session.presets().tool_presets[at].clone()))
}

/// After the Preset Manager renamed or deleted the tool preset at `at` of `before`, the Tool Presets panel's selection
/// follows it as after the panel's own rename or delete, when `selected` (the row it was on) is that preset: a rename
/// moves it to the renamed row, found by its stored name (the one name the list has more of than before) and its
/// tool and options, a delete clears it. A preset of the same name that is not the selected row leaves it alone, and so
/// does a rename that leaves no single row to move to: the selection is cleared then, as it is when rows can't be told apart.
fn follow_tool_preset_selection(app: &mut PhotocraftApp, before: &[String], selected: Option<(usize, ToolPreset)>, at: usize, deleted: bool) {
    let id = preset_browser::TOOL_PRESETS.id;
    let Some((selected_at, row)) = selected else { return };
    if selected_at != at {
        return;
    }
    if deleted {
        app.ui.presets_ui.selected.remove(id);
        app.ui.presets_ui.tool_selection = None;
        return;
    }
    let names = tool_preset_names(app);
    let count = |names: &[String], name: &str| names.iter().filter(|n| *n == name).count();
    let mut kept = before.to_vec();
    kept.remove(at);
    let Some(renamed) = names.iter().find(|name| count(&names, name) > count(&kept, name)).cloned() else { return };
    let rows = &app.session.presets().tool_presets;
    let mut found = rows.iter().enumerate().filter(|(_, p)| p.name == renamed && p.tool == row.tool && p.options == row.options);
    let key = match (found.next(), found.next()) {
        (Some((index, _)), None) => Some(tool_presets::row_key(&renamed, rows[..index].iter().filter(|p| p.name == renamed).count())),
        _ => None,
    };
    match key {
        Some(key) => tool_presets::remember_selection(app, &key),
        None => {
            app.ui.presets_ui.selected.remove(id);
            app.ui.presets_ui.tool_selection = None;
        }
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

#[cfg(test)]
#[path = "preset_manager_kinds_tests.rs"]
mod preset_manager_kinds_tests;
