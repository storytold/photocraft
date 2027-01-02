//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::ui::contract::{Bind, Entry};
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

/// Opens the Preset Manager, on Contours every time ([`show_tools`] then turns it to Tools).
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.rows(load_rows(app, "contours"));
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
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_kind_keys(app, ctx);
    take_manager(app);
}

/// Export/Import Presets as a family of the parameter dialogs: OK runs the export or import.
/// The name dialog of the row menu's Rename… also answers here: OK renames the preset it opened on.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily { check: Some(check_name), ..ParamFamily::new(|key| key == IO || key == NAME, run_family) };

/// The key of the name dialog the row menu's Rename… opens.
const NAME: &str = "edit.presets.presetManager.name";

fn run_family(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    if result.key == NAME { refresh_rows(app) } else { run_io(app, ctx, result) }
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
    let rows = load_rows(app, &kind);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.rows(rows);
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
    if let Err(error) = edit_row(app, kind, event) {
        app.ui.status = error;
    }
}

fn edit_row(app: &mut PhotocraftApp, kind: &str, event: PresetEvent<usize>) -> Result<(), String> {
    let (request, deleted) = match event {
        PresetEvent::Rename { key, text, .. } => (json!({"action": "rename", "kind": kind, "index": key, "newName": text}), None),
        PresetEvent::Delete(key) => (json!({"action": "delete", "kind": kind, "index": key}), Some(key)),
        _ => return Ok(()),
    };
    let chosen = (kind == "customShapes").then(|| preset_browser::shapes_before_manager_edit(app, deleted));
    // A tool preset's names before the edit, and the row the Tool Presets panel has selected: the selection follows that row.
    let tools_before = (kind == "tools").then(|| (tool_preset_names(app), selected_tool_row(app)));
    let at = request["index"].as_u64().and_then(|at| usize::try_from(at).ok());
    app.run("edit.presets.presetManager", request)?;
    if let Some(chosen) = chosen {
        preset_browser::keep_chosen_shapes(app, chosen);
    }
    if let (Some((before, selected)), Some(at)) = (tools_before, at) {
        follow_tool_preset_selection(app, &before, selected, at, deleted.is_some());
    }
    Ok(())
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

/// A row menu entry chosen on `kind`'s preset at `index`: Rename… opens the kind's name dialog, Delete deletes at once.
/// New… and Convert to Brush Preset are greyed and do nothing.
fn run_menu(app: &mut PhotocraftApp, kind: &str, index: usize, command: &str) {
    match command {
        RENAME => open_name(app, kind, index),
        DELETE => run_event(app, kind, PresetEvent::Delete(index)),
        _ => {}
    }
}

fn rename_data(app: &PhotocraftApp, kind: &str, index: usize) -> Value {
    let presets = app.session.presets();
    match kind {
        "tools" => json!(presets.tool_presets.get(index)),
        "contours" => json!(index.checked_sub(photocraft_engine::layer_style::CONTOURS.len()).and_then(|at| presets.contours.get(at))),
        _ => Value::Null,
    }
}

/// The name dialog over `kind`'s preset at `index`, titled for the kind, its current name selected.
fn open_name(app: &mut PhotocraftApp, kind: &str, index: usize) {
    let Some(current) = load_names(app, kind).get(index).cloned() else { return };
    let title = if kind == "tools" { tl!("Tool Preset Name") } else { tl!("Contour Name") };
    let start = current.clone();
    let captured = json!({"kind": kind, "index": index, "name": current, "preset": rename_data(app, kind, index)});
    crate::dialogs::params::open_param_unsaved(app, NAME, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(start.clone())).select_on_focus()];
        ParamDialog::command(NAME, title, rows).values(Bind::bound(fields))
    });
}

/// Check the selected row and rename it before the dialog closes.
fn check_name(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if result.key != NAME {
        return Ok(());
    }
    let text = result.fields.text("name").filter(|name| !name.trim().is_empty()).ok_or_else(|| Label::from(tl!("Enter a name.").to_owned()))?;
    let captured = crate::dialogs::params::captured(app, NAME);
    let changed = || Label::from(tl!("The preset changed. Select it again to rename it.").to_owned());
    let kind = captured["kind"].as_str().ok_or_else(changed)?;
    let index = captured["index"].as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(changed)?;
    let name = captured["name"].as_str().ok_or_else(changed)?;
    if load_names(app, kind).get(index).map(String::as_str) != Some(name) || rename_data(app, kind, index) != captured["preset"] {
        return Err(changed());
    }
    edit_row(app, kind, PresetEvent::rename(index, text.to_owned())).map_err(Label::from)
}

fn refresh_rows(app: &mut PhotocraftApp) {
    let Some(shown) = app.framework.dialogs.get::<Manager>().map(|manager| manager.kind().clone()) else { return };
    let rows = load_rows(app, &shown);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.rows(rows);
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

#[test]
fn a_refused_tool_rename_keeps_the_name_dialog_open() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let names = load_names(&mut app, "tools");
    let taken = names.iter().find(|name| *name != &names[0]).unwrap();
    open_name(&mut app, "tools", 0);
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!(taken)).unwrap();
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert_eq!(load_names(&mut app, "tools"), names);

    app.session.presets_mut().tool_presets[0].options = json!({"changedForTest": true});
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("Replacement")).unwrap();
    let error = crate::dialogs::testing::confirm(&mut app, id).unwrap_err();
    assert!(error.contains("preset changed"), "{error}");
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert_eq!(load_names(&mut app, "tools"), names);
}

#[test]
fn a_standard_contour_refuses_rename_without_closing_the_dialog() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let names = load_names(&mut app, "contours");
    open_name(&mut app, "contours", 0);
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("New contour name")).unwrap();
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err());
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert_eq!(load_names(&mut app, "contours"), names);
}

#[test]
fn a_replaced_user_contour_cannot_receive_a_pending_rename() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let make = "layer.layerStyle.contours.new";
    app.run(make, json!({"name": "Hill", "contour": "Gaussian"})).unwrap();
    let names = load_names(&mut app, "contours");
    let index = names.iter().position(|name| name == "Hill").unwrap();
    open_name(&mut app, "contours", index);
    crate::dialogs::testing::show(&mut app);
    let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
    app.run("layer.layerStyle.contours.delete", json!({"name": "Hill"})).unwrap();
    app.run(make, json!({"name": "Hill", "contour": "Linear"})).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("Ridge")).unwrap();
    let error = crate::dialogs::testing::confirm(&mut app, id).unwrap_err();
    assert!(error.contains("preset changed"), "{error}");
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some());
    assert_eq!(load_names(&mut app, "contours"), names);
}

#[cfg(test)]
#[path = "preset_manager_shape_tests.rs"]
mod preset_manager_shape_tests;

#[cfg(test)]
#[path = "preset_manager_context_menu_tests.rs"]
mod preset_manager_context_menu_tests;

#[cfg(test)]
#[path = "preset_manager_kinds_tests.rs"]
mod preset_manager_kinds_tests;
