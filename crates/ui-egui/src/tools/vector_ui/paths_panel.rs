use craft::behavior::geometry::SelectionOperation;
use craft::behavior::kurbo;
use craft::draw::ui::paths::{PathKind, PathRow as FwRow, PathsCommands, PathsEvent, PathsFooterButton, PathsPanel};
use craft::ui::contract::Entry;
use craft::ui::menu::MenuRow;

use super::shapes::hex;
use super::{Document, LayerContent, Path, PhotocraftApp, Value, json};
use crate::direct_select::PathRef;
use crate::theme::Tokens;

// ---------------------------------------------------------------------------------------------
// Paths panel

/// What a Paths panel row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathRow {
    Saved,
    Work,
    /// The selected layer's shape path or vector mask (temporary, italic).
    Layer,
}

/// A Paths panel row.
#[derive(Clone, Debug)]
pub struct PathEntry {
    pub name: String,
    pub path: Path,
    pub kind: PathRow,
    /// The `Layer` row is the layer's vector mask (else its shape path).
    pub vector_mask: bool,
}

/// The layer's own row ("<Layer> Shape Path" or "<Layer> Vector Mask") with its path, and whether it is the vector
/// mask. A shape layer or a layer with a vector mask has one; other layers, type on a path included, have none.
fn layer_row(l: &photocraft_doc::Layer) -> Option<(String, Path, bool)> {
    match &l.content {
        LayerContent::Shape(sh) => Some((format!("{} Shape Path", l.name), sh.path.clone(), false)),
        _ => l.vector_mask.as_ref().map(|v| (format!("{} Vector Mask", l.name), v.path.clone(), true)),
    }
}

/// Whether the active layer has its own row in the Paths panel, the row that `"layer"` names in the engine's commands.
/// Mirrors `layer_row` without cloning the path; keep the two in step.
pub(crate) fn has_layer_row(doc: &Document, active: Option<photocraft_doc::LayerId>) -> bool {
    active.and_then(|id| doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)) || l.vector_mask.is_some())
}

/// The Paths panel's rows, top to bottom: saved paths, the work path, then the selected layer's
/// shape path ("<Layer> Shape Path") or vector mask ("<Layer> Vector Mask"), like Photoshop.
pub fn path_rows(doc: &Document, active: Option<photocraft_doc::LayerId>) -> Vec<PathEntry> {
    let mut rows: Vec<_> =
        doc.paths.iter().map(|p| PathEntry { name: p.name.clone(), path: p.path.clone(), kind: PathRow::Saved, vector_mask: false }).collect();
    if let Some(wp) = &doc.work_path {
        rows.push(PathEntry { name: "Work Path".into(), path: wp.clone(), kind: PathRow::Work, vector_mask: false });
    }
    if let Some(l) = active.and_then(|id| doc.layer(id))
        && let Some((name, path, vector_mask)) = layer_row(l)
    {
        rows.push(PathEntry { name, path, kind: PathRow::Layer, vector_mask });
    }
    rows
}

/// Photoshop's default name for a saved path: the first free "Path N", counting from the number of
/// saved paths.
fn free_path_name(doc: &Document) -> String {
    let mut n = doc.paths.len().saturating_add(1);
    while doc.paths.iter().any(|p| p.name == format!("Path {n}")) {
        n = n.saturating_add(1);
        if n == usize::MAX {
            break;
        }
    }
    format!("Path {n}")
}

/// The rows with their keys: the one place a row's `PathRef` is assigned. A saved path is keyed by its
/// position in `doc.paths`, which is also its position among the rows.
fn keyed_rows(doc: &Document, active: Option<photocraft_doc::LayerId>) -> Vec<(PathRef, PathEntry)> {
    let mut saved = 0;
    path_rows(doc, active)
        .into_iter()
        .map(|entry| {
            let key = match entry.kind {
                PathRow::Saved => {
                    saved += 1;
                    PathRef::Saved(saved - 1)
                }
                PathRow::Work => PathRef::Work,
                PathRow::Layer => PathRef::Layer(active.map_or(0, |id| id.0)),
            };
            (key, entry)
        })
        .collect()
}

/// Whether a layer row is the layer's vector mask (else its shape path).
fn is_vector_mask(entry: &PathEntry) -> bool {
    entry.kind == PathRow::Layer && entry.vector_mask
}

/// The framework kind of a row.
fn kind_of(entry: &PathEntry) -> PathKind {
    match entry.kind {
        PathRow::Saved => PathKind::Saved,
        PathRow::Work => PathKind::Work,
        PathRow::Layer if is_vector_mask(entry) => PathKind::VectorMask,
        PathRow::Layer => PathKind::ShapePath,
    }
}

/// The outline of a document path for a row thumbnail.
fn outline(path: &Path) -> kurbo::BezPath {
    let mut out = kurbo::BezPath::new();
    for sub in &path.subpaths {
        let Some(first) = sub.knots.first() else { continue };
        let pt = |p: photocraft_geom::Point| kurbo::Point::new(p.x, p.y);
        out.move_to(pt(first.anchor));
        for [_, c1, c2, p1] in sub.segments() {
            out.curve_to(pt(c1), pt(c2), pt(p1));
        }
        if sub.closed {
            out.close_path();
        }
    }
    out
}

/// The engine's name of a row: "work", "layer" or the saved path's name.
fn name_of(doc: &Document, key: &PathRef) -> Option<String> {
    match key {
        PathRef::Saved(i) => doc.paths.get(*i).map(|p| p.name.clone()),
        PathRef::Work => Some("work".into()),
        PathRef::Layer(_) | PathRef::TypePath(_) => Some("layer".into()),
        PathRef::Pen => None,
    }
}

/// The params that address a row's path: its `name`, plus `"saved": true` on a saved path called "layer", which the
/// engine would otherwise read as the active layer's path (#21546). `extra` is an object of the command's other params.
fn target(doc: &Document, key: &PathRef, extra: Value) -> Option<Value> {
    let name = name_of(doc, key)?;
    let mut params = json!({"name": name});
    if is_saved_layer(doc, key) {
        params["saved"] = json!(true);
    }
    Some(with_params(params, extra))
}

/// Is the row a saved path called "layer", which a bare name would send to the active layer's path (#21546)?
fn is_saved_layer(doc: &Document, key: &PathRef) -> bool {
    matches!(key, PathRef::Saved(_)) && name_of(doc, key).is_some_and(|name| name == "layer")
}

/// `params` with the members of the object `extra` added.
fn with_params(mut params: Value, extra: Value) -> Value {
    if let (Some(into), Some(from)) = (params.as_object_mut(), extra.as_object()) {
        into.extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    params
}

/// The Stroke Path dialog for the parts of the path `name` that Path Selection has selected, else for the whole path.
fn open_stroke_dialog(app: &mut PhotocraftApp, name: &str, saved: bool) {
    match crate::canvas_tool_menu::subpaths_selected_on(app, name, saved) {
        Some(subpaths) => crate::canvas_tool_menu::pen_dialogs::open_subpaths(app, "path.stroke", name, &subpaths, saved),
        None => crate::canvas_tool_menu::pen_dialogs::open_target(app, "path.stroke", name, saved),
    }
}

/// The row an engine name stands for.
fn key_of_name(doc: &Document, name: &str, active: Option<photocraft_doc::LayerId>) -> Option<PathRef> {
    match name {
        "work" => Some(PathRef::Work),
        "layer" => active.map(|id| PathRef::Layer(id.0)),
        _ => doc.paths.iter().position(|p| p.name == name).map(PathRef::Saved),
    }
}

/// The engine command the row menu's Make Symmetry Path runs on its row's path (#17383).
pub(crate) const MAKE_SYMMETRY_PATH: &str = "paint.symmetryFromPath";
/// The engine command the row menu's Disable Symmetry Path runs.
pub(crate) const DISABLE_SYMMETRY_PATH: &str = "paint.symmetryDisable";

/// Whether the row `key` is the painting symmetry in force: the active symmetry path, or the work or
/// layer path the symmetry was made from.
fn is_active_symmetry(st: &photocraft_engine::DocState, key: &PathRef) -> bool {
    match key {
        PathRef::Saved(i) => st.doc.paths.get(*i).is_some_and(|p| photocraft_engine::symmetry_cmds::is_symmetry_of(st.symmetry.as_ref(), p)),
        // A layer's path is the symmetry only on the layer it was taken from.
        PathRef::Layer(id) => match st.symmetry.as_ref() {
            Some(photocraft_engine::symmetry_cmds::PaintingSymmetry::Path(axis)) if axis.source == "layer" => {
                axis.layer.or(st.active_layer) == Some(photocraft_doc::LayerId(*id))
            }
            _ => false,
        },
        _ => name_of(&st.doc, key).is_some_and(|name| st.symmetry.as_ref().and_then(|sym| sym.path_source()) == Some(name.as_str())),
    }
}

/// The app's entries at the end of a row's menu, after a separator: Make Symmetry Path (greyed on the
/// row that is already the active symmetry and on a saved path called "layer") and Disable Symmetry Path (greyed while no symmetry is on).
pub(crate) fn symmetry_entries(app: &PhotocraftApp, key: &PathRef) -> Vec<MenuRow<String>> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let named = name_of(&st.doc, key).is_some();
    vec![
        Entry::separator().into(),
        // A saved path called "layer" is greyed: `paint.symmetryFromPath` takes only the name and would read the layer's path.
        Entry::new(MAKE_SYMMETRY_PATH.to_owned(), tl!("Make Symmetry Path").to_string())
            .enabled(named && !is_active_symmetry(st, key) && !is_saved_layer(&st.doc, key))
            .into(),
        Entry::new(DISABLE_SYMMETRY_PATH.to_owned(), tl!("Disable Symmetry Path").to_string()).enabled(st.symmetry.is_some()).into(),
    ]
}

/// Runs an engine command; an error goes to the status line.
fn run(app: &mut PhotocraftApp, command: &str, params: Value) -> Option<Value> {
    match app.run(command, params) {
        Ok(v) => Some(v),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            None
        }
    }
}

/// The command that deletes a row. A shape layer's path is the shape: the context menu's Delete Path
/// deletes the layer (#6552, `shape_deletes_layer`), the footer's Delete runs `path.delete` on it.
fn delete_command(app: &PhotocraftApp, key: &PathRef, shape_deletes_layer: bool) -> Option<(&'static str, Value)> {
    let st = app.session.active()?;
    let entry = keyed_rows(&st.doc, st.active_layer).into_iter().find(|(k, _)| k == key).map(|(_, e)| e)?;
    let layer = match key {
        PathRef::Layer(id) => *id,
        _ => 0,
    };
    if is_vector_mask(&entry) {
        Some(("layer.vectorMask.delete", json!({"layer": layer})))
    } else if entry.kind == PathRow::Layer && shape_deletes_layer {
        Some(("layer.delete", json!({"layer": layer})))
    } else {
        Some(("path.delete", target(&st.doc, key, json!({}))?))
    }
}

/// The History step of the panel's Duplicate Path (`path.set` `historyName`), as the reference application names it
/// (#31588).
const DUPLICATE_PATH: &str = "Duplicate Path";

/// The engine command a row command of the panel runs on `path`. Stroke Path is the engine command here; `apply`
/// asks for its tool first. Rename Path has no command: the panel opens its in-place field itself.
pub(crate) fn command_params(app: &PhotocraftApp, command: PathsCommands, path: &PathRef) -> Option<(&'static str, Value)> {
    let st = app.session.active()?;
    let _ = name_of(&st.doc, path)?;
    match command {
        PathsCommands::MakeSelection => Some(("path.toSelection", target(&st.doc, path, json!({"remember": false}))?)),
        PathsCommands::FillPath => Some(("path.fill", target(&st.doc, path, json!({}))?)),
        PathsCommands::StrokePath => Some(("path.stroke", target(&st.doc, path, json!({}))?)),
        PathsCommands::SavePath => (*path == PathRef::Work).then(|| ("path.rename", json!({"name": "work", "to": free_path_name(&st.doc)}))),
        PathsCommands::DuplicatePath => {
            let entry = keyed_rows(&st.doc, st.active_layer).into_iter().find(|(k, _)| k == path).map(|(_, e)| e)?;
            if entry.kind == PathRow::Work {
                return None;
            }
            // "Path 1 copy" as in the reference application (#31588); a name already taken numbers on from 2, since
            // `path.set` would replace a saved path of the same name.
            let taken = |name: &str| st.doc.paths.iter().any(|p| p.name == name);
            let mut copy = format!("{} copy", entry.name);
            let mut n = 2usize;
            while taken(&copy) && n < usize::MAX {
                copy = format!("{} copy {n}", entry.name);
                n += 1;
            }
            let path = photocraft_engine::vector_cmds::path_json(&entry.path);
            Some(("path.set", json!({"name": copy, "path": path, "historyName": DUPLICATE_PATH})))
        }
        PathsCommands::DeletePath => delete_command(app, path, true),
        _ => None,
    }
}

/// The one mapping from the panel's events to commands. A row command takes its row from the event, and the selected
/// row when the event has none.
pub(crate) fn apply(app: &mut PhotocraftApp, event: PathsEvent<PathRef>) {
    let Some(st) = app.session.active() else { return };
    let (doc, active) = (st.doc.clone(), st.active_layer);
    match event {
        PathsEvent::Select(key) => {
            // Selecting the Work Path ends the hide from Make Selection (#6079).
            if key == Some(PathRef::Work) {
                app.ui.hidden_work_path = None;
            }
            let saved = key.as_ref().is_some_and(|key| is_saved_layer(&doc, key));
            let selected = key.and_then(|key| name_of(&doc, &key));
            // Another target starts the anchor tools' two Escape presses again (#12745); the same one keeps the stage. A saved
            // path called like the layer's own path is another target with the same name.
            if selected != app.ui.selected_path || saved != app.ui.selected_path_saved {
                app.ui.direct_selection.escape_hidden = None;
            }
            app.ui.selected_path_saved = saved;
            app.ui.selected_path = selected;
            // A selection made here is no ↩ right after a Freeform Pen stroke (#12833).
            app.ui.freeform_enter_ready = None;
            app.ui.direct_selection.escape_work = None;
            crate::direct_select::clear_stale_escape(app);
        }
        PathsEvent::LoadSelection { key, operation, .. } => {
            let mode = match operation {
                SelectionOperation::Add => "add",
                SelectionOperation::Subtract => "subtract",
                SelectionOperation::Intersect => "intersect",
                _ => "replace",
            };
            let Some(params) = target(&doc, &key, json!({"mode": mode, "remember": false})) else { return };
            run(app, "path.toSelection", params);
        }
        PathsEvent::Rename { key, text, .. } => {
            let Some(params) = target(&doc, &key, json!({"to": text})) else { return };
            // The renamed (or just saved) path stays the panel's target.
            if run(app, "path.rename", params).is_some() {
                // Only a saved path called "layer" is told apart from the layer's own path, as `Select` records it.
                app.ui.selected_path_saved = matches!(key, PathRef::Saved(_) | PathRef::Work) && text == "layer";
                app.ui.selected_path = Some(text);
            }
        }
        PathsEvent::Command { command, key, .. } => {
            let target = key.or_else(|| app.ui.selected_path.as_deref().and_then(|n| key_of_name(&doc, n, active)));
            let Some(target) = target else { return };
            if command == PathsCommands::StrokePath {
                // Stroke Path… asks for the tool first, as in Photoshop (#2978).
                if let Some(name) = name_of(&doc, &target) {
                    open_stroke_dialog(app, &name, is_saved_layer(&doc, &target));
                }
            } else if let Some((cmd, params)) = command_params(app, command, &target) {
                // The copy becomes the panel's target, as in the reference application (#31588), and so does the path the
                // Work Path was saved as.
                let copy = match command {
                    PathsCommands::DuplicatePath => params["name"].as_str().map(str::to_owned),
                    PathsCommands::SavePath => params["to"].as_str().map(str::to_owned),
                    _ => None,
                };
                if run(app, cmd, params).is_some()
                    && let Some(copy) = copy
                {
                    app.ui.selected_path_saved = false;
                    app.ui.selected_path = Some(copy);
                    app.ui.direct_selection.escape_hidden = None;
                }
            }
        }
        PathsEvent::Menu { key, command, .. } => {
            let params = match command.as_str() {
                MAKE_SYMMETRY_PATH => name_of(&doc, &key).map(|name| json!({"name": name})),
                DISABLE_SYMMETRY_PATH => Some(json!({})),
                _ => None,
            };
            if let Some(params) = params {
                run(app, &command, params);
            }
        }
        PathsEvent::Footer { button, rows, mods, .. } => {
            let selected =
                rows.first().cloned().or_else(|| app.ui.selected_path.as_deref().and_then(|n| key_of_name(&doc, n, active))).unwrap_or(PathRef::Work);
            let name = name_of(&doc, &selected).unwrap_or_else(|| "work".into());
            let base = target(&doc, &selected, json!({})).unwrap_or_else(|| json!({"name": "work"}));
            match button {
                PathsFooterButton::Fill => {
                    // The button ignores the Fill Path dialog's settings and resets them (#29250).
                    crate::canvas_tool_menu::pen_dialogs::forget_fill(app.ctx());
                    run(app, "path.fill", with_params(base, json!({"color": hex(app.session.tools.foreground)})));
                }
                PathsFooterButton::Stroke if mods.alt => {
                    // Alt-click opens the Stroke Path dialog, as in Photoshop (#2978).
                    open_stroke_dialog(app, &name, is_saved_layer(&doc, &selected));
                }
                PathsFooterButton::Stroke => {
                    let mut params = with_params(base, json!({"tool": "brush"}));
                    if let Some(subpaths) = crate::canvas_tool_menu::subpaths_selected_on(app, &name, is_saved_layer(&doc, &selected)) {
                        params["subpaths"] = json!(subpaths);
                    }
                    if let Err(e) = crate::canvas_tool_menu::pen_dialogs::stroke(app, params) {
                        app.ui.status = e;
                        app.ui.status_error = true;
                    }
                }
                // Alt opens Make Selection on Subtract, Shift+Alt on Intersect (#29278).
                PathsFooterButton::Load if mods.alt && !(mods.shift && (mods.cmd || mods.ctrl)) => {
                    let operation = if mods.shift { "intersect" } else { "subtract" };
                    crate::canvas_tool_menu::pen_dialogs::open_make_selection(app, &name, is_saved_layer(&doc, &selected), operation);
                }
                PathsFooterButton::Load => {
                    let (feather, anti_alias) = photocraft_engine::vector_cmds::make_selection_values(&app.session);
                    run(app, "path.toSelection", with_params(base, json!({"feather": feather, "antiAlias": anti_alias})));
                }
                PathsFooterButton::WorkPath => {
                    let tolerance = crate::canvas_tool_menu::pen_dialogs::work_path_tolerance(app.ctx());
                    run(app, "select.toWorkPath", json!({"tolerance": tolerance}));
                }
                PathsFooterButton::VectorMask => {
                    run(app, "layer.vectorMask.fromPath", base);
                }
                PathsFooterButton::New => {
                    let params = json!({"name": free_path_name(&doc), "path": {"subpaths": []}, "historyName": "New Path"});
                    if run(app, "path.set", params).is_some() {
                        // A fresh name appends a saved row after the existing ones.
                        apply(app, PathsEvent::Select(Some(PathRef::Saved(doc.paths.len()))));
                    }
                }
                PathsFooterButton::Delete => {
                    let targets = if rows.is_empty() { vec![selected] } else { rows };
                    delete_rows(app, &targets);
                }
                _ => {}
            }
        }
        PathsEvent::FooterDrop { button, rows, .. } => match button {
            PathsFooterButton::Delete => delete_rows(app, &rows),
            PathsFooterButton::Load => {
                if let Some(params) = rows.first().and_then(|k| target(&doc, k, json!({"remember": false}))) {
                    run(app, "path.toSelection", params);
                }
            }
            PathsFooterButton::New => {
                let commands: Vec<_> = rows.iter().filter_map(|k| command_params(app, PathsCommands::DuplicatePath, k)).collect();
                for (cmd, params) in commands {
                    run(app, cmd, params);
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Deletes `rows`. Every row becomes a command by name (or layer id) before the first runs: a saved path's key is its
/// position, which the first deletion shifts.
fn delete_rows(app: &mut PhotocraftApp, rows: &[PathRef]) {
    let commands: Vec<_> = rows.iter().filter_map(|k| delete_command(app, k, false)).collect();
    for (cmd, params) in commands {
        run(app, cmd, params);
    }
}

pub fn paths_panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(st) = app.session.active() else {
        let t = Tokens::get(ui.ctx());
        ui.label(egui::RichText::new(tl!("No document")).color(t.text_faint));
        return;
    };
    let doc = st.doc.clone();
    let can_fill = st.active_layer.and_then(|id| doc.layer(id)).is_some_and(|l| l.surface().is_some());
    let selected = app.ui.selected_path.clone();
    let rows: Vec<FwRow<PathRef>> = keyed_rows(&doc, st.active_layer)
        .into_iter()
        .map(|(key, entry)| {
            let kind = kind_of(&entry);
            let engine_name = name_of(&doc, &key);
            let name = if entry.kind == PathRow::Work { tl!("Work Path").to_string() } else { entry.name.clone() };
            let symmetry = is_active_symmetry(st, &key);
            let mut row = FwRow::new(key, kind, name, outline(&entry.path));
            row.selected = selected.is_some() && selected == engine_name;
            row.symmetry = symmetry;
            row
        })
        .collect();
    let size = kurbo::Size::new(doc.size.width.max(1) as f64, doc.size.height.max(1) as f64);

    // Whether the panel's list (the id `PathsPanel` gives it) has the keyboard, read before the panel shows: the Enter
    // that commits a rename gives it back to the list in this pass.
    let list = ui.scope_id().with("paths-rows");
    let on_list = craft::ui::runtime::focus::is_focused(ui.ctx(), list);
    let menu_app: &PhotocraftApp = app;
    let events =
        PathsPanel::new(&rows, size).can_fill(can_fill).work_name(free_path_name(&doc)).row_menu(|key| symmetry_entries(menu_app, key)).show(ui).events;
    for event in events {
        apply(app, event);
    }
    // The list has no use for a bare Enter, so with Delete Anchor Point it is the tool's (#33466).
    let enter =
        |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none());
    if on_list
        && app.ui.tool == crate::state::Tool::DeleteAnchorPoint
        && !crate::canvas::tools::in_gesture(app)
        && craft::ui::runtime::keys::pass_events(ui.ctx()).iter().any(|(_, event)| enter(event))
        && super::host::put_targeted_path_away(app)
    {
        // The rows were laid out with the path still selected.
        ui.ctx().request_repaint();
    }
}

// ---------------------------------------------------------------------------------------------
// Paths panel menu (#31548)

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};

/// The entries of the Paths panel menu. Every entry is the app's own (app scope), also those the framework's
/// `PathsCommands` has: those are scoped to the panel's body, which would take them from the menu and show its own
/// states, without the menu's Save Path… on a layer path or the hidden and locked layer rule. Each entry runs what the
/// button or row menu entry of its name runs ([`paths_run_fired`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "pathsMenu")]
pub(crate) enum PathsMenuCommand {
    /// New Path…, Save Path… while the Work Path or a layer's own path is targeted.
    #[command(label = "New Path…")]
    NewPath,
    #[command(label = "Duplicate Path…")]
    DuplicatePath,
    #[command(label = "Delete Path")]
    DeletePath,
    #[command(label = "Make Work Path…")]
    MakeWorkPath,
    #[command(label = "Make Selection…")]
    MakeSelection,
    /// Fill Path…, Fill Subpath… while Path Selection has subpaths of the targeted path selected.
    #[command(label = "Fill Path…")]
    FillPath,
    /// Stroke Path…, Stroke Subpath… while Path Selection has subpaths of the targeted path selected.
    #[command(label = "Stroke Path…")]
    StrokePath,
    #[command(label = "Clipping Path…")]
    ClippingPath,
    #[command(label = "Make Symmetry Path")]
    MakeSymmetryPath,
    #[command(label = "Disable Symmetry Path")]
    DisableSymmetryPath,
    /// Shown greyed: the Paths panel has no options dialog yet.
    #[command(label = "Panel Options…")]
    PanelOptions,
}

/// Every entry of the Paths panel menu, in menu order.
const ALL_ENTRIES: [PathsMenuCommand; 11] = [
    PathsMenuCommand::NewPath,
    PathsMenuCommand::DuplicatePath,
    PathsMenuCommand::DeletePath,
    PathsMenuCommand::MakeWorkPath,
    PathsMenuCommand::MakeSelection,
    PathsMenuCommand::FillPath,
    PathsMenuCommand::StrokePath,
    PathsMenuCommand::ClippingPath,
    PathsMenuCommand::MakeSymmetryPath,
    PathsMenuCommand::DisableSymmetryPath,
    PathsMenuCommand::PanelOptions,
];

/// The targeted row of the Paths panel, from the app's state alone (the menu is built while another tab of the group
/// may be shown): its key, its kind, the engine name and whether that name is a saved path called "layer".
struct Targeted {
    key: PathRef,
    kind: PathRow,
    name: String,
    saved: bool,
    path: Path,
}

fn targeted(app: &PhotocraftApp) -> Option<Targeted> {
    let st = app.session.active()?;
    // The selection names a path of the document it was made in, as `path_selected` checks.
    if !app.path_document.as_ref().is_some_and(|(id, ..)| *id == st.doc.id) {
        return None;
    }
    let name = app.ui.selected_path.as_deref()?;
    let key = if app.ui.selected_path_saved {
        st.doc.paths.iter().position(|p| p.name == name).map(PathRef::Saved)?
    } else {
        key_of_name(&st.doc, name, st.active_layer)?
    };
    let (key, entry) = keyed_rows(&st.doc, st.active_layer).into_iter().find(|(k, _)| *k == key)?;
    let saved = is_saved_layer(&st.doc, &key);
    Some(Targeted { name: name_of(&st.doc, &key)?, kind: entry.kind, saved, path: entry.path, key })
}

/// The subpaths Path Selection has selected on the targeted path; `None` when the entries act on the whole path.
fn targeted_subpaths(app: &PhotocraftApp, t: &Targeted) -> Option<Vec<usize>> {
    crate::canvas_tool_menu::subpaths_selected_on(app, &t.name, t.saved)
}

/// Whether Fill Path (`stroke` false) or Stroke Path can paint what they paint now. A targeted alpha channel or Quick Mask
/// is painted instead of the layer. With a layer mask targeted, Stroke Path paints the mask of a pixel or an adjustment
/// layer (`strokes_layer_mask`), which only Lock All and a hidden layer refuse; Fill Path, and either command with a
/// filter mask targeted, paint the layer's pixels (`path_fill` ignores the mask target): a pixel layer (a shape layer
/// greys them, though its rendering has a surface) that is shown (it and the groups around it visible) and has neither
/// Lock All nor Lock Image Pixels on, its own or a group's.
fn fills_active_layer(app: &PhotocraftApp, stroke: bool) -> bool {
    if photocraft_engine::channel_cmds::edits_channel(&app.session) {
        return true;
    }
    app.session.active().is_some_and(|st| {
        let Some(id) = st.active_layer else { return false };
        let locks = st.doc.effective_locks(id);
        let shown = st.doc.path_of(id).is_some_and(|path| st.doc.shown_at(&path));
        let Some(layer) = st.doc.layer(id) else { return false };
        if stroke && app.layer_mask_targeted() {
            return matches!(layer.content, LayerContent::Raster(_) | LayerContent::Adjustment(_)) && shown && !locks.all;
        }
        matches!(layer.content, LayerContent::Raster(_)) && shown && !locks.all && !locks.pixels
    })
}

/// The rows of the Paths panel menu, in the reference application's order, under their fixed labels (Keyboard Shortcuts
/// and Edit › Menus list these); the dock adds Close and Close Tab Group.
pub(crate) fn paths_menu_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    menu_rows(false, false)
}

/// [`paths_menu_rows`] as the open menu shows them: New Path… reads Save Path… on the Work Path and a layer's own path,
/// and Fill/Stroke Path… read Fill/Stroke Subpath… while Path Selection has subpaths of the targeted path selected.
pub(crate) fn paths_shown_menu_rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    let t = targeted(app);
    let subpaths = t.as_ref().is_some_and(|t| targeted_subpaths(app, t).is_some());
    let save = t.as_ref().is_some_and(|t| matches!(t.kind, PathRow::Work | PathRow::Layer));
    menu_rows(save, subpaths)
}

fn menu_rows(save: bool, subpaths: bool) -> Vec<PanelRow> {
    use PathsMenuCommand as C;
    let row = |label: &str, command: C| PanelRow::Labelled(label.to_string().into(), CommandRef::from(command));
    vec![
        row(if save { tl!("Save Path…") } else { tl!("New Path…") }, C::NewPath),
        row(tl!("Duplicate Path…"), C::DuplicatePath),
        row(tl!("Delete Path"), C::DeletePath),
        PanelRow::Separator,
        row(tl!("Make Work Path…"), C::MakeWorkPath),
        PanelRow::Separator,
        row(tl!("Make Selection…"), C::MakeSelection),
        row(if subpaths { tl!("Fill Subpath…") } else { tl!("Fill Path…") }, C::FillPath),
        row(if subpaths { tl!("Stroke Subpath…") } else { tl!("Stroke Path…") }, C::StrokePath),
        PanelRow::Separator,
        row(tl!("Clipping Path…"), C::ClippingPath),
        PanelRow::Separator,
        row(tl!("Make Symmetry Path"), C::MakeSymmetryPath),
        row(tl!("Disable Symmetry Path"), C::DisableSymmetryPath),
        PanelRow::Separator,
        row(tl!("Panel Options…"), C::PanelOptions),
    ]
}

/// Whether each entry of the Paths panel menu can run now, as measured in the reference application (#31548).
pub(crate) fn paths_menu_states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    use PathsMenuCommand as C;
    let st = app.session.active();
    let t = targeted(app);
    let kind = t.as_ref().map(|t| t.kind);
    let path_of_kind = |kinds: &[PathRow]| kind.is_some_and(|k| kinds.contains(&k));
    let symmetry = st.is_some_and(|st| st.symmetry.is_some());
    let is_symmetry = st.zip(t.as_ref()).is_some_and(|(st, t)| is_active_symmetry(st, &t.key));
    // A saved path called "layer": `paint.symmetryFromPath` takes only a name and would read the layer's own path.
    let saved_layer = t.as_ref().is_some_and(|t| t.saved);
    // Whether the engine would run the command on the target it paints (a targeted mask filled in, as the row menu's
    // call gets it).
    let engine_runs = |id: &str| app.session.is_enabled_with(id, &app.with_mask_target(id, json!({})));
    let on = |command: C| match command {
        C::NewPath => st.is_some(),
        C::DuplicatePath => path_of_kind(&[PathRow::Saved]),
        C::DeletePath | C::MakeSelection => t.is_some(),
        C::FillPath => t.is_some() && fills_active_layer(app, false) && engine_runs("path.fill"),
        C::StrokePath => t.is_some() && fills_active_layer(app, true) && engine_runs("path.stroke"),
        C::MakeWorkPath => app.session.is_enabled("select.toWorkPath"),
        // The Clipping Path dialog sets the path it opens on, and only a saved path can be one.
        C::ClippingPath => path_of_kind(&[PathRow::Saved]),
        C::MakeSymmetryPath => path_of_kind(&[PathRow::Saved, PathRow::Work]) && !is_symmetry && !saved_layer,
        C::DisableSymmetryPath => symmetry,
        C::PanelOptions => false,
    };
    ALL_ENTRIES.iter().map(|&command| (CommandRef::from(command), CommandState::new().enabled(on(command)))).collect()
}

/// What [`paths_menu_states`] reads: the rules (the active document, its layers, paths and symmetry among them) and
/// the targeted path.
#[derive(craft::ui::contract::MemoProps)]
struct PathsMenuFacts<'a> {
    rules: crate::menus::facts::RuleFacts<'a>,
    #[memo_props(hash = "a path name: a plain string")]
    selected: &'a Option<String>,
    saved: bool,
}

/// [`paths_menu_states`], derived from [`PathsMenuFacts`].
pub(crate) fn paths_source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let facts = PathsMenuFacts { rules: crate::menus::facts::RuleFacts::of(app), selected: &app.ui.selected_path, saved: app.ui.selected_path_saved };
    crate::app::framework::derived_states(app, name, &facts, || paths_menu_states(app))
}

/// Runs a fired entry of the Paths panel menu on the targeted path; `false` for another set's command.
pub(crate) fn paths_run_fired(app: &mut PhotocraftApp, _ctx: &egui::Context, command: &CommandRef) -> bool {
    use PathsMenuCommand as C;
    let Some(command) = C::from_ref(command) else { return false };
    // A fired entry the state greys (a stale menu, automation) does nothing, and says so.
    if !paths_menu_states(app).iter().any(|(c, s)| *c == CommandRef::from(command) && s.is_enabled()) {
        app.ui.status = if command == C::PanelOptions {
            tl!("The Paths panel has no options yet").to_string()
        } else {
            tl!("This Paths menu entry is not available now").to_string()
        };
        app.ui.status_error = true;
        return true;
    }
    let t = targeted(app);
    let key = t.as_ref().map(|t| t.key);
    // The row menu's entry of the same name on the targeted row.
    let row_command = |app: &mut PhotocraftApp, cmd: PathsCommands| {
        if let Some(key) = key {
            apply(app, PathsEvent::command(cmd, Some(key)));
        }
    };
    match command {
        C::NewPath => match &t {
            // The row menu's Save Path… on the Work Path.
            Some(t) if t.kind == PathRow::Work => row_command(app, PathsCommands::SavePath),
            // A layer's own path is saved as a new path under the next free name (not measured in the reference).
            Some(t) if t.kind == PathRow::Layer => save_layer_path(app, &t.path),
            // The new button's action with Alt held: where its Alt-click opens the New Path dialog (#31553) the entry
            // opens it too; until then both make the next "Path N" at once.
            _ => apply(app, PathsEvent::footer(PathsFooterButton::New, Vec::new(), craft::keymap::Mods { alt: true, ..craft::keymap::Mods::NONE })),
        },
        C::DuplicatePath => row_command(app, PathsCommands::DuplicatePath),
        C::DeletePath => row_command(app, PathsCommands::DeletePath),
        // Path Selection's selected subpaths only, as the canvas menu's Make Selection… loads them.
        C::MakeSelection => match t.as_ref().and_then(|t| targeted_subpaths(app, t).map(|subpaths| (t, subpaths))) {
            Some((t, subpaths)) => crate::canvas_tool_menu::pen_dialogs::open_subpaths(app, "path.toSelection", &t.name, &subpaths, t.saved),
            None => row_command(app, PathsCommands::MakeSelection),
        },
        C::FillPath | C::StrokePath => {
            let (cmd, engine) = if command == C::FillPath { (PathsCommands::FillPath, "path.fill") } else { (PathsCommands::StrokePath, "path.stroke") };
            // Path Selection's Fill Subpath… and Stroke Subpath… while it has subpaths of the path selected.
            match t.as_ref().and_then(|t| targeted_subpaths(app, t).map(|subpaths| (t, subpaths))) {
                Some((t, subpaths)) => crate::canvas_tool_menu::pen_dialogs::open_subpaths(app, engine, &t.name, &subpaths, t.saved),
                None => row_command(app, cmd),
            }
        }
        C::MakeWorkPath => crate::canvas_tool_menu::pen_dialogs::open(app, "select.toWorkPath", ""),
        C::ClippingPath => {
            if let Some(t) = &t {
                crate::canvas_tool_menu::pen_dialogs::open_target(app, "path.clippingPath.set", &t.name, t.saved);
            }
        }
        C::MakeSymmetryPath => {
            if let Some(t) = &t {
                apply(app, PathsEvent::menu(t.key, MAKE_SYMMETRY_PATH));
            }
        }
        C::DisableSymmetryPath => {
            apply(app, PathsEvent::menu(key.unwrap_or(PathRef::Work), DISABLE_SYMMETRY_PATH));
        }
        C::PanelOptions => {}
    }
    true
}

/// Saves a layer's shape path or vector mask as a new saved path under the next free name, which becomes the
/// panel's target.
fn save_layer_path(app: &mut PhotocraftApp, path: &Path) {
    let Some(st) = app.session.active() else { return };
    let name = free_path_name(&st.doc);
    let params = json!({"name": name, "path": photocraft_engine::vector_cmds::path_json(path)});
    if run(app, "path.set", params).is_some() {
        app.ui.selected_path_saved = false;
        app.ui.selected_path = Some(name);
        app.ui.direct_selection.escape_hidden = None;
    }
}
