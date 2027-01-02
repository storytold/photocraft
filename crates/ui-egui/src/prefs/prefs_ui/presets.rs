//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use craft::behavior::IconId;
use craft::ui::contract::{Bind, Entry};
use craft::ui::dialog::{Alert, DialogId, PromptAnswer, PromptChoice, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetManagerEdit, PresetRow};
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

/// Load… is the first general action. Save Set… is the first selection action.
const LOAD: usize = 0;
const SAVE_SET: usize = 0;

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

/// A tool row can keep its name when its tool or options change.
fn row_stamp(app: &mut PhotocraftApp, kind: &str) -> Value {
    match kind {
        "tools" => {
            let changes = tool_presets::rows_changes(app);
            let mut seen = std::collections::HashSet::new();
            let twins = app.session.presets().tool_presets.iter().any(|r| !seen.insert((&r.name, &r.tool, &r.options)));
            // A write can exchange identical rows without changing the list of values.
            if twins { json!([changes, tool_presets::revision(app)]) } else { json!(changes) }
        }
        "contours" => photocraft_engine::contour_lib_cmds::to_json(&app.session.presets().contours),
        _ => json!(load_names(app, kind)),
    }
}

/// Opens the Preset Manager, on Contours every time ([`show_tools`] then turns it to Tools).
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    manager.rows(load_rows(app, "contours"));
    app.prefs_rt.manager_rows = Some((manager.id(), row_stamp(app, "contours")));
    manager.actions(actions_for("contours"));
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
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    take_kind_keys(app, ctx);
    take_manager(app);
}

/// Export/Import Presets as a family of the parameter dialogs: OK runs the export or import.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily::new(|key| key == IO, run_io);

fn take_manager(app: &mut PhotocraftApp) {
    let Some(manager) = app.framework.dialogs.get_mut::<Manager>() else { return };
    let id = manager.id();
    let mut taken = manager.take();
    let shown = manager.kind().clone();
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() && taken.item_presses.is_empty() && taken.edits.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // The browser emits one Delete per row. Handle the selection as one Delete button press.
    let mut rows = Vec::new();
    taken.events.retain(|event| match event {
        PresetEvent::Delete(row) => {
            rows.push(*row);
            false
        }
        _ => true,
    });
    if !rows.is_empty() {
        taken.edits.push(PresetManagerEdit::Delete(rows));
    }
    let edits = taken.edits.len() + taken.events.iter().filter(|e| matches!(e, PresetEvent::Rename { .. })).count();
    // Each queued edit refers to the rows on screen before the first edit.
    if !kind_changed && edits != 0 && (edits > 1 || Some((id, row_stamp(app, &kind))) != app.prefs_rt.manager_rows) {
        crate::dialogs::alerts::report_error(app, tl!("The presets changed. Select them again."));
    } else if !kind_changed {
        for event in taken.events {
            run_event(app, &kind, event);
        }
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
    if !kind_changed && taken.item_presses.iter().any(|press| press.action == SAVE_SET) {
        crate::dialogs::alerts::report_error(app, tl!("Saving a set of presets is not supported yet."));
    }
    refresh_manager(app, &kind);
    if kind_changed && let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        manager.actions(actions_for(&kind));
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
        PresetManagerEdit::Delete(indices) if kind == "tools" => ask_delete(app, indices),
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
    let Some(id) = app.framework.dialogs.get::<Manager>().filter(|manager| manager.kind() == kind).map(|manager| manager.id()) else { return };
    let rows = load_rows(app, kind);
    let stamp = (id, row_stamp(app, kind));
    let changed = app.prefs_rt.manager_rows.as_ref() != Some(&stamp);
    app.prefs_rt.manager_rows = Some(stamp);
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>() {
        if changed {
            // The hosted manager clears selection on a name change. Equal names can hide a move.
            manager.names(Vec::new());
        }
        manager.rows(rows);
    }
}

/// The tool rows selected when the delete question opened.
struct PendingDelete {
    indices: Vec<usize>,
    rows: Value,
}

/// Delete on tool presets: asks "Delete the tool preset?", also with several selected.
fn ask_delete(app: &mut PhotocraftApp, indices: Vec<usize>) {
    let rows = row_stamp(app, "tools");
    let prompt = StandardPrompt::custom(tl!("Delete the tool preset?").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(PendingDelete { indices, rows });
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first, then delete the presets again."));
    }
}

/// The answer to "Delete the tool preset?": OK deletes the presets, unless the list changed since the press.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PendingDelete { indices, rows }) = answer.take_tag::<PendingDelete>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        if row_stamp(app, "tools") == rows {
            delete(app, "tools", indices);
        } else {
            refresh_manager(app, "tools");
            crate::dialogs::alerts::report_error(app, tl!("The presets changed. Select them again to delete them."));
        }
    }
    true
}

/// Rename…: the name dialog over `kind`'s preset at `index`, its current name selected.
fn open_name(app: &mut PhotocraftApp, kind: &str, index: usize) {
    let Some(current) = load_names(app, kind).get(index).cloned() else { return };
    let title = name_title(kind);
    let captured = json!({"kind": kind, "index": index, "name": current, "rows": row_stamp(app, kind)});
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
    if row_stamp(app, kind) != captured["rows"] || load_names(app, kind).get(index).map(String::as_str) != Some(opened) {
        refresh_manager(app, kind);
        crate::dialogs::alerts::report_error(app, tl!("The preset changed. Select it again to rename it."));
        return;
    }
    let name = cut_name(result.fields.text("name").unwrap_or_default());
    if name != opened {
        run_event(app, kind, PresetEvent::rename(index, name));
    }
    refresh_manager(app, kind);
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
#[path = "preset_manager_buttons_tests.rs"]
mod preset_manager_buttons_tests;

#[cfg(test)]
#[path = "preset_manager_kinds_tests.rs"]
mod preset_manager_kinds_tests;
