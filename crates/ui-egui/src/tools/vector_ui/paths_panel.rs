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

/// The Paths panel's rows, top to bottom: saved paths, the work path, then the selected layer's
/// shape path ("<Layer> Shape Path") or vector mask ("<Layer> Vector Mask"), like Photoshop.
pub fn path_rows(doc: &Document, active: Option<photocraft_doc::LayerId>) -> Vec<PathEntry> {
    let mut rows: Vec<_> =
        doc.paths.iter().map(|p| PathEntry { name: p.name.clone(), path: p.path.clone(), kind: PathRow::Saved, vector_mask: false }).collect();
    if let Some(wp) = &doc.work_path {
        rows.push(PathEntry { name: "Work Path".into(), path: wp.clone(), kind: PathRow::Work, vector_mask: false });
    }
    if let Some(l) = active.and_then(|id| doc.layer(id)) {
        let layer_path = match &l.content {
            LayerContent::Shape(sh) => Some((format!("{} Shape Path", l.name), sh.path.clone(), false)),
            _ => l.vector_mask.as_ref().map(|v| (format!("{} Vector Mask", l.name), v.path.clone(), true)),
        };
        if let Some((name, path, vector_mask)) = layer_path {
            rows.push(PathEntry { name, path, kind: PathRow::Layer, vector_mask });
        }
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

/// The row an engine name stands for.
fn key_of_name(doc: &Document, name: &str, active: Option<photocraft_doc::LayerId>) -> Option<PathRef> {
    match name {
        "work" => Some(PathRef::Work),
        "layer" => active.map(|id| PathRef::Layer(id.0)),
        _ => doc.paths.iter().position(|p| p.name == name).map(PathRef::Saved),
    }
}

/// The row the panel's selection means: the identity that travelled with the name, when that
/// row is still there, else the name's own row. A saved path may carry the name the path
/// commands read as another path ("work" in any spelling, "layer"), and then the name alone
/// points at the wrong row.
fn selected_key(doc: &Document, active: Option<photocraft_doc::LayerId>, name: Option<&str>, selected: Option<PathRef>) -> Option<PathRef> {
    // A saved row that is gone: the name alone must not resolve to another path (a saved path
    // named "layer" would land in the active layer's path), so the selection means nothing.
    if selection_is_gone(doc, name, selected) {
        return None;
    }
    match selected_ref(doc, name, selected) {
        // The layer's path row is the active layer's, as it is now: the id it was selected with
        // may belong to a layer that is no longer active.
        Some(PathRef::Layer(_)) | Some(PathRef::TypePath(_)) => active.map(|id| PathRef::Layer(id.0)),
        Some(key) => Some(key),
        None => name.and_then(|n| key_of_name(doc, n, active)),
    }
}

/// The row the panel's selection means, when the identity still fits the name. A stale one (the
/// name was set on its own) says nothing about the rows.
///
/// A saved path may carry the name the path commands read as another path ("work" in any
/// spelling, "layer"), and then the name alone does not say which row was picked: the panel's
/// row says it.
pub(crate) fn selected_ref(doc: &Document, name: Option<&str>, selected: Option<PathRef>) -> Option<PathRef> {
    let name = name?;
    match selected {
        // The saved row, as long as it still carries the name.
        Some(PathRef::Saved(i)) if doc.paths.get(i).is_some_and(|p| p.name == name) => Some(PathRef::Saved(i)),
        // The saved row moved: a path before it was deleted and the row has another index now.
        // Its name finds it again, so the row keeps its kind: a saved path named like the work
        // path stays that saved path, instead of falling back to the name's other row (the work
        // path the path commands would read it as).
        Some(PathRef::Saved(_)) => doc.paths.iter().position(|p| p.name == name).map(PathRef::Saved),
        // The work path row, as long as the name is the work path's.
        Some(PathRef::Work) => photocraft_engine::vector_cmds::is_work(Some(name)).then_some(PathRef::Work),
        // The layer's path row, as long as the name is the layer's.
        Some(key @ (PathRef::Layer(_) | PathRef::TypePath(_))) => (name == "layer").then_some(key),
        _ => None,
    }
}

/// Whether the panel's selection named a saved row that is gone: its path was deleted and the
/// name it carried is left behind. The name alone must not resolve to another path then — a
/// saved path named "layer" would land in the active layer's path.
pub(crate) fn selection_is_gone(doc: &Document, name: Option<&str>, selected: Option<PathRef>) -> bool {
    matches!(selected, Some(PathRef::Saved(_))) && name.is_some() && selected_ref(doc, name, selected).is_none()
}

/// Whether the row `key` is the selected one. The row's identity decides: a saved path may
/// carry the name the path commands read as another path ("work" in any spelling, "layer"), and
/// then the name alone marks two rows at once.
fn row_is_selected(key: &PathRef, selected: Option<PathRef>) -> bool {
    match selected {
        None => true,
        Some(selected) => matches!(
            (selected, key),
            (PathRef::Work, PathRef::Work)
                | (PathRef::Layer(_), PathRef::Layer(_))
                | (PathRef::TypePath(_), PathRef::TypePath(_))
                | (PathRef::Saved(_), PathRef::Saved(_))
        ),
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
/// row that is already the active symmetry) and Disable Symmetry Path (greyed while no symmetry is on).
pub(crate) fn symmetry_entries(app: &PhotocraftApp, key: &PathRef) -> Vec<MenuRow<String>> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let named = name_of(&st.doc, key).is_some();
    vec![
        Entry::separator().into(),
        Entry::new(MAKE_SYMMETRY_PATH.to_owned(), tl!("Make Symmetry Path").to_string()).enabled(named && !is_active_symmetry(st, key)).into(),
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
        Some(("path.delete", json!({"name": name_of(&st.doc, key)?})))
    }
}

/// The engine command a row command of the panel runs on `path`. Stroke Path is the engine command here; `apply`
/// asks for its tool first. Rename Path has no command: the panel opens its in-place field itself.
pub(crate) fn command_params(app: &PhotocraftApp, command: PathsCommands, path: &PathRef) -> Option<(&'static str, Value)> {
    let st = app.session.active()?;
    let name = name_of(&st.doc, path)?;
    match command {
        PathsCommands::MakeSelection => Some(("path.toSelection", json!({"name": name}))),
        PathsCommands::FillPath => Some(("path.fill", json!({"name": name}))),
        PathsCommands::StrokePath => Some(("path.stroke", json!({"name": name}))),
        PathsCommands::SavePath => (*path == PathRef::Work).then(|| ("path.rename", json!({"name": "work", "to": free_path_name(&st.doc)}))),
        PathsCommands::DuplicatePath => {
            let entry = keyed_rows(&st.doc, st.active_layer).into_iter().find(|(k, _)| k == path).map(|(_, e)| e)?;
            if entry.kind == PathRow::Work {
                return None;
            }
            let mut n = 1usize;
            while st.doc.paths.iter().any(|p| p.name == format!("{} copy {n}", entry.name)) {
                n = n.saturating_add(1);
                if n == usize::MAX {
                    break;
                }
            }
            let copy = format!("{} copy {n}", entry.name);
            Some(("path.set", json!({"name": copy, "path": photocraft_engine::vector_cmds::path_json(&entry.path)})))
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
        PathsEvent::Select(None) => {
            app.ui.selected_path = None;
            app.ui.selected_path_ref = None;
        }
        PathsEvent::Select(Some(key)) => {
            // Selecting the Work Path ends the hide from Make Selection (#6079).
            if key == PathRef::Work {
                app.ui.hidden_work_path = None;
            }
            let name = name_of(&doc, &key);
            // The row the selection means: a saved path may carry a name the path commands
            // resolve to another path ("work" in any spelling, "layer"), and then the name
            // alone does not say which row was picked.
            app.ui.selected_path_ref = if name.is_some() { Some(key) } else { None };
            app.ui.selected_path = name;
        }
        PathsEvent::LoadSelection { key, operation, .. } => {
            let Some(name) = name_of(&doc, &key) else { return };
            let mode = match operation {
                SelectionOperation::Add => "add",
                SelectionOperation::Subtract => "subtract",
                SelectionOperation::Intersect => "intersect",
                _ => "replace",
            };
            run(app, "path.toSelection", json!({"name": name, "mode": mode}));
        }
        PathsEvent::Rename { key, text, .. } => {
            let Some(name) = name_of(&doc, &key) else { return };
            // The renamed (or just saved) path stays the panel's target.
            if run(app, "path.rename", json!({"name": name, "to": text})).is_some() {
                // The renamed path is a saved path now, even when the work path was saved under
                // a new name: the row it is, not the name it carries.
                let saved = app.session.active().and_then(|st| st.doc.paths.iter().position(|p| p.name == text));
                app.ui.selected_path = Some(text);
                app.ui.selected_path_ref = saved.map(PathRef::Saved);
            }
        }
        PathsEvent::Command { command, key, .. } => {
            let target = key.or_else(|| selected_key(&doc, active, app.ui.selected_path.as_deref(), app.ui.selected_path_ref));
            let Some(target) = target else { return };
            if command == PathsCommands::StrokePath {
                // Stroke Path… asks for the tool first, as in Photoshop (#2978).
                if let Some(name) = name_of(&doc, &target) {
                    crate::canvas_tool_menu::pen_dialogs::open(app, "path.stroke", &name);
                }
            } else if let Some((cmd, params)) = command_params(app, command, &target) {
                run(app, cmd, params);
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
            // A saved row that is gone leaves the name behind: the panel marks no row. The
            // buttons that act on a path must not fall back to the work path then — they would
            // fill, stroke or delete an unrelated path (review on #10482).
            let gone = selection_is_gone(&doc, app.ui.selected_path.as_deref(), app.ui.selected_path_ref);
            let selected = rows
                .first()
                .cloned()
                .or_else(|| selected_key(&doc, active, app.ui.selected_path.as_deref(), app.ui.selected_path_ref))
                // The work path is the fallback when no row is selected — but a saved row that
                // is gone is not a selection: it must not fall back to the work path.
                .or_else(|| (!gone).then_some(PathRef::Work));
            let name = selected.as_ref().and_then(|s| name_of(&doc, s));
            match button {
                PathsFooterButton::Fill => {
                    let Some(name) = name else { return };
                    run(app, "path.fill", json!({"name": name, "color": hex(app.session.tools.foreground)}));
                }
                PathsFooterButton::Stroke if mods.alt => {
                    // Alt-click opens the Stroke Path dialog, as in Photoshop (#2978).
                    let Some(name) = name else { return };
                    crate::canvas_tool_menu::pen_dialogs::open(app, "path.stroke", &name);
                }
                PathsFooterButton::Stroke => {
                    let Some(name) = name else { return };
                    run(app, "path.stroke", json!({"name": name, "tool": "brush"}));
                }
                PathsFooterButton::Load => {
                    let Some(name) = name else { return };
                    run(app, "path.toSelection", json!({"name": name}));
                }
                PathsFooterButton::WorkPath => {
                    run(app, "select.toWorkPath", json!({"tolerance": 2.0}));
                }
                PathsFooterButton::VectorMask => {
                    let Some(name) = name else { return };
                    run(app, "layer.vectorMask.fromPath", json!({"name": name}));
                }
                PathsFooterButton::New => {
                    run(app, "path.set", json!({"name": free_path_name(&doc), "path": {"subpaths": []}}));
                }
                PathsFooterButton::Delete => {
                    let Some(selected) = selected else { return };
                    let targets = if rows.is_empty() { vec![selected] } else { rows };
                    delete_rows(app, &targets);
                }
                _ => {}
            }
        }
        PathsEvent::FooterDrop { button, rows, .. } => match button {
            PathsFooterButton::Delete => delete_rows(app, &rows),
            PathsFooterButton::Load => {
                if let Some(name) = rows.first().and_then(|k| name_of(&doc, k)) {
                    run(app, "path.toSelection", json!({"name": name}));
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
    let selected_ref = selected_ref(&doc, selected.as_deref(), app.ui.selected_path_ref);
    // A saved row that is gone marks no row: its name alone would mark the row the name stands
    // for (the active layer's path for a saved path named "layer").
    let gone = selection_is_gone(&doc, selected.as_deref(), app.ui.selected_path_ref);
    let rows: Vec<FwRow<PathRef>> = keyed_rows(&doc, st.active_layer)
        .into_iter()
        .map(|(key, entry)| {
            let kind = kind_of(&entry);
            let engine_name = name_of(&doc, &key);
            let name = if entry.kind == PathRow::Work { tl!("Work Path").to_string() } else { entry.name.clone() };
            let symmetry = is_active_symmetry(st, &key);
            let mut row = FwRow::new(key, kind, name, outline(&entry.path));
            row.selected = !gone && selected.is_some() && selected == engine_name && row_is_selected(&key, selected_ref);
            row.symmetry = symmetry;
            row
        })
        .collect();
    let size = kurbo::Size::new(doc.size.width.max(1) as f64, doc.size.height.max(1) as f64);

    let menu_app: &PhotocraftApp = app;
    let events =
        PathsPanel::new(&rows, size).can_fill(can_fill).work_name(free_path_name(&doc)).row_menu(|key| symmetry_entries(menu_app, key)).show(ui).events;
    for event in events {
        apply(app, event);
    }
}
