//! Edit › Presets › Preset Manager and Export/Import Presets, as hosted dialogs read back by `take`.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use craft::ui::contract::{Bind, Entry};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::list::ThumbAspect;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetManagerView, PresetRow};
use craft::ui::primitives::{FacePaint, StrokeWidth};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::{Env, Label};
use photocraft_doc::Contour;
use photocraft_doc::adjust::CurvePoint;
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
        take_manager(app, ctx);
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

/// The kinds whose list the gear menu shows in other views (#26027).
const VIEW_KINDS: [&str; 2] = ["contours", "tools"];

/// The views `kind` offers in the manager's gear menu, in the menu's order, and the one it shows until another is
/// picked: Tools on Small List, Contours on Small Thumbnail, as in the reference application.
fn views_for(kind: &str) -> Option<(Vec<PresetManagerView>, PresetManagerView)> {
    type V = PresetManagerView;
    match kind {
        "contours" => Some((vec![V::TextOnly, V::SmallThumbnail, V::LargeThumbnail, V::SmallList, V::LargeList], V::SmallThumbnail)),
        "tools" => Some((vec![V::TextOnly, V::SmallList, V::LargeList], V::SmallList)),
        _ => None,
    }
}

/// Where the views picked in the manager are kept while the app runs, so a reopened manager shows each kind as it was
/// left. They are not saved.
fn picked_views_id() -> egui::Id {
    egui::Id::unique("photocraft.presetManager.views")
}

fn picked_views(ctx: &egui::Context) -> Vec<(String, PresetManagerView)> {
    ctx.data(|d| d.get_temp::<Vec<(String, PresetManagerView)>>(picked_views_id())).unwrap_or_default()
}

/// A contour's thumbnail: its curve, output over input, as the engine interpolates it, in the surface's ink.
fn contour_face(points: &[CurvePoint], corners: &[bool]) -> FacePaint {
    let lut = photocraft_compose::adjust::contour_curve_lut(points, corners);
    let mut key = DefaultHasher::new();
    "contour".hash(&mut key);
    for level in &lut {
        level.to_bits().hash(&mut key);
    }
    FacePaint::new(key.finish(), move |cx, rect| {
        let rect = rect.shrink(rect.height() * 0.12);
        let last = lut.len().saturating_sub(1).max(1) as f32;
        let curve: Vec<egui::Pos2> = lut
            .iter()
            .enumerate()
            .map(|(at, level)| egui::pos2(rect.left() + rect.width() * at as f32 / last, rect.bottom() - rect.height() * level.clamp(0.0, 1.0)))
            .collect();
        cx.painter.add(egui::Shape::line(curve, egui::Stroke::new(cx.stroke_width(StrokeWidth::Medium), cx.ink())));
    })
}

/// The curves of the Contours list, in its order: the standard contours, then the user's.
fn contour_curves(app: &PhotocraftApp) -> Vec<(Vec<CurvePoint>, Vec<bool>)> {
    let standard = photocraft_engine::layer_style::CONTOURS
        .iter()
        .map(|(_, points)| (points.iter().map(|&(input, output, _)| CurvePoint { input, output }).collect(), points.iter().map(|point| point.2).collect()));
    let user = app.session.presets().contours.iter().map(|contour| match contour {
        Contour::Linear => (vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 1.0 }], Vec::new()),
        Contour::Custom { points, corners, .. } => (points.clone(), corners.clone()),
    });
    standard.chain(user).collect()
}

/// `kind`'s presets: their names, and for a kind with views the rows with the thumbnails the views draw (a tool
/// preset's tool icon, a contour's curve). Without thumbnails, or when they don't match the names one for one, the
/// rows are the names.
fn load_list(app: &mut PhotocraftApp, kind: &str) -> (Vec<String>, Option<Vec<PresetRow<usize>>>) {
    let names = load_names(app, kind);
    let faces: Vec<FacePaint> = match kind {
        // The Tool Presets panel's rows, with each tool's icon.
        "tools" => return (names, Some(load_rows(app, kind))),
        "contours" => contour_curves(app).iter().map(|(points, corners)| contour_face(points, corners)).collect(),
        _ => return (names, None),
    };
    if faces.len() != names.len() {
        return (names, None);
    }
    let rows = names
        .iter()
        .zip(faces)
        .enumerate()
        .map(|(at, (name, face))| PresetRow::item(at, name.clone(), 0).tooltip(name.clone()).preview_face(ThumbAspect::SQUARE, face))
        .collect();
    (names, Some(rows))
}

fn set_list(manager: &mut Manager, (names, rows): (Vec<String>, Option<Vec<PresetRow<usize>>>)) {
    match rows {
        Some(rows) => manager.rows(rows),
        None => manager.names(names),
    }
}

/// Opens the Preset Manager, on Contours every time ([`show_tools`] then turns it to Tools). Each kind shows the view it
/// was left in while the app runs.
pub(crate) fn open_manager(app: &mut PhotocraftApp) -> DialogId {
    let mut manager = Manager::new(tl!("Preset Manager"), kinds(), "contours".to_string());
    let picked = picked_views(app.ctx());
    for kind in VIEW_KINDS {
        if let Some((offered, default)) = views_for(kind) {
            let view = picked.iter().find(|(each, _)| each == kind).map_or(default, |(_, view)| *view);
            manager.views(kind.to_string(), offered, view);
        }
    }
    set_list(&mut manager, load_list(app, "contours"));
    manager.actions(actions_for("contours"));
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
    take_manager(app, ctx);
}

/// Export/Import Presets as a family of the parameter dialogs: OK runs the export or import.
pub(crate) const PRESETS_FAMILY: ParamFamily = ParamFamily::new(|key| key == IO, run_io);

fn take_manager(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(manager) = app.framework.dialogs.get_mut::<Manager>() else { return };
    let id = manager.id();
    let taken = manager.take();
    let shown = manager.kind().clone();
    // The views of the open manager, picked in its gear menu or through its `view` field, for the next opening.
    let views: Vec<(String, PresetManagerView)> =
        VIEW_KINDS.iter().filter_map(|kind| manager.view(&kind.to_string()).map(|view| (kind.to_string(), view))).collect();
    ctx.data_mut(|d| d.insert_temp(picked_views_id(), views));
    if taken.kind.is_none() && taken.events.is_empty() && taken.actions.is_empty() {
        return;
    }
    let kind_changed = taken.kind.is_some();
    let kind = taken.kind.unwrap_or(shown);
    // Events of a pass that also changed the kind name rows of the old list, which the new kind's rows replace.
    if !kind_changed {
        run_loaded_events(app, id, &kind, taken.events);
    }
    // Load… is the first and only action, offered for Brushes.
    if taken.actions.contains(&0) {
        let _ = app.open_dialog_file();
    }
    let list = load_list(app, &kind);
    let tool_rows = (kind == "tools").then(|| (id, tool_presets::rows_changes(app)));
    if let Some(manager) = app.framework.dialogs.get_mut::<Manager>().filter(|manager| manager.id() == id) {
        set_list(manager, list);
        app.prefs_rt.manager_tool_rows = tool_rows;
        if kind_changed {
            manager.actions(actions_for(&kind));
        }
    }
}

fn run_loaded_events(app: &mut PhotocraftApp, id: DialogId, kind: &str, events: impl IntoIterator<Item = PresetEvent<usize>>) {
    for event in events {
        if kind == "tools" && matches!(&event, PresetEvent::Rename { .. } | PresetEvent::Delete(_)) {
            let version = tool_presets::rows_changes(app);
            if app.prefs_rt.manager_tool_rows != Some((id, version)) {
                preset_browser::report_stale_tool_preset(app);
                break;
            }
        }
        run_event(app, kind, event);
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
#[path = "preset_manager_view_modes_tests.rs"]
mod preset_manager_view_modes_tests;

#[cfg(test)]
#[path = "preset_manager_kinds_tests.rs"]
mod preset_manager_kinds_tests;
