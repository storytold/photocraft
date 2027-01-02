use craft::behavior::geometry::SelectionOperation;
use craft::behavior::kurbo;
use craft::draw::ui::paths::{PathKind, PathRow as FwRow, PathsCommands, PathsEvent, PathsFooterButton, PathsPanel};
use craft::ui::contract::Entry;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::menu::MenuRow;
use photocraft_doc::LayerId;

use super::shapes::hex;
use super::{Document, LayerContent, Path, PhotocraftApp, Value, json};
use crate::dialogs::alerts;
use crate::direct_select::PathRef;
use crate::panels::timeline_ui;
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

/// The panel target's row, including the distinction between the two paths that can be named "layer".
fn selected_key(app: &PhotocraftApp, doc: &Document, active: Option<LayerId>) -> Option<PathRef> {
    let name = app.ui.selected_path.as_deref()?;
    match name {
        "work" => Some(PathRef::Work),
        "layer" if !app.ui.selected_path_saved => active.map(|id| PathRef::Layer(id.0)),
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

/// The command for deleting a row. The footer's Delete refuses a shape path. The row menu's Delete Path
/// handles it by deleting the shape layer (#6552, `shape_deletes_layer`).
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
            let target = key.or_else(|| selected_key(app, &doc, active));
            let Some(target) = target else { return };
            match command {
                PathsCommands::StrokePath => {
                    // Stroke Path… asks for the tool first, as in Photoshop (#2978).
                    if let Some(name) = name_of(&doc, &target) {
                        open_stroke_dialog(app, &name, is_saved_layer(&doc, &target));
                    }
                }
                PathsCommands::FillPath => {
                    if let Some(name) = name_of(&doc, &target) {
                        crate::canvas_tool_menu::pen_dialogs::open_target(app, "path.fill", &name, is_saved_layer(&doc, &target));
                    }
                }
                PathsCommands::MakeSelection => {
                    if let Some(name) = name_of(&doc, &target) {
                        crate::canvas_tool_menu::pen_dialogs::open_target(app, "path.toSelection", &name, is_saved_layer(&doc, &target));
                    }
                }
                _ => {
                    if let Some((cmd, params)) = command_params(app, command, &target) {
                        // The copy becomes the panel's target, as in the reference application (#31588).
                        let copy = (command == PathsCommands::DuplicatePath).then(|| params["name"].as_str().map(str::to_owned)).flatten();
                        if run(app, cmd, params).is_some()
                            && let Some(copy) = copy
                        {
                            app.ui.selected_path_saved = false;
                            app.ui.selected_path = Some(copy);
                            app.ui.direct_selection.escape_hidden = None;
                        }
                    }
                }
            }
        }
        PathsEvent::Menu { key, command, .. } => {
            let params = match command.as_str() {
                MAKE_SYMMETRY_PATH => {
                    if let Some(name) = name_of(&doc, &key) {
                        crate::symmetry_ui::make_from_panel(app, &name);
                    }
                    None
                }
                DISABLE_SYMMETRY_PATH => Some(json!({})),
                _ => None,
            };
            if let Some(params) = params {
                run(app, &command, params);
            }
        }
        PathsEvent::Footer { button, rows, mods, .. } => {
            let selected = rows.first().cloned().or_else(|| selected_key(app, &doc, active));
            // A stale selection must not send Delete to the Work Path by default.
            if button == PathsFooterButton::Delete && selected.is_none() && app.ui.selected_path.is_some() {
                return;
            }
            let selected = selected.unwrap_or(PathRef::Work);
            let name = name_of(&doc, &selected).unwrap_or_else(|| "work".into());
            let base = target(&doc, &selected, json!({})).unwrap_or_else(|| json!({"name": "work"}));
            match button {
                PathsFooterButton::Fill if mods.alt => {
                    crate::canvas_tool_menu::pen_dialogs::open_target(app, "path.fill", &name, is_saved_layer(&doc, &selected));
                }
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
                    use craft::ui::patterns::form_dialogs::DialogFields;
                    use craft::ui::runtime::memory::{SaveKey, saved_value};

                    // #29327: a plain click strokes with the active tool when it is one of the
                    // dialog's Tool list; any other tool strokes with the tool confirmed last in
                    // the dialog (#31554), the Brush when none was. The remembered Simulate
                    // Pressure applies in both cases, and neither the active tool nor the
                    // dialog's remembered tool changes.
                    let key = SaveKey::named(crate::dialogs::params::memory_scope("path.stroke"));
                    let remembered = saved_value::<Option<DialogFields>>(app.ctx(), &key);
                    let tool = crate::canvas_tool_menu::pen_dialogs::stroke_tool_name(app.ui.tool)
                        .or_else(|| remembered.as_ref().and_then(|fields| fields.text("tool")))
                        .unwrap_or("brush");
                    let pressure = crate::canvas_tool_menu::pen_dialogs::remembered_simulate_pressure(app.ctx());
                    let mut params = with_params(base, json!({"tool": tool, "simulatePressure": pressure}));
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
                PathsFooterButton::WorkPath if mods.alt => {
                    crate::canvas_tool_menu::pen_dialogs::open(app, "select.toWorkPath", "");
                }
                PathsFooterButton::WorkPath => {
                    let tolerance = crate::canvas_tool_menu::pen_dialogs::work_path_tolerance(app.ctx());
                    run(app, "select.toWorkPath", json!({"tolerance": tolerance}));
                }
                PathsFooterButton::VectorMask => {
                    run(app, "layer.vectorMask.fromPath", base);
                }
                PathsFooterButton::New if mods.alt => {
                    crate::canvas_tool_menu::pen_dialogs::open(app, "path.set", &free_path_name(&doc));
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
                    trash_paths(app, &targets, mods.alt);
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

/// Capture commands while the row indices still refer to the displayed paths. A name can be reused after deletion.
/// If opening the question paused playback, a cancellation can resume it while the document is still as captured.
pub(crate) struct DeletePaths {
    document: photocraft_doc::DocId,
    opening: Option<u64>,
    revision: u64,
    active: Option<LayerId>,
    playing: bool,
    commands: Vec<(&'static str, Value)>,
}

fn trash_paths(app: &mut PhotocraftApp, rows: &[PathRef], skip: bool) {
    let Some(st) = app.session.active() else { return };
    let Some(commands) = rows.iter().map(|key| delete_command(app, key, false)).collect::<Option<Vec<_>>>() else { return };
    // A bare "layer" would delete a saved path of that name. A shape path belongs to its layer.
    if commands.iter().any(|(cmd, params)| *cmd == "path.delete" && params["name"] == "layer" && params["saved"] != true) {
        alerts::report_error(app, tl!("A shape path cannot be deleted separately from its layer.").to_string());
        return;
    }
    let asked = DeletePaths {
        document: st.doc.id,
        opening: app.session.document_serial(st.doc.id),
        revision: st.revision,
        active: st.active_layer,
        playing: app.ui.timeline.playing(),
        commands,
    };
    if skip {
        let deleted = asked.delete(app);
        return report_delete(app, deleted);
    }
    let message = match rows {
        [] => return,
        [key] => {
            let Some((_, entry)) = keyed_rows(&st.doc, st.active_layer).into_iter().find(|(k, _)| k == key) else { return };
            let name = if entry.kind == PathRow::Work { tl!("Work Path").to_string() } else { entry.name };
            crate::i18n::fmt(tl!("Delete the path \"{name}\"?"), &[("name", &name)])
        }
        _ => tl!("Delete the selected paths?").to_string(),
    };
    let prompt = StandardPrompt::custom(message)
        .title(tl!("PhotoCraft").to_owned())
        .icon(craft::behavior::IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(asked);
    if alerts::open_prompt(app, prompt).is_ok() {
        // Playback advances the document revision that the answer is checked against.
        timeline_ui::stop(app);
    }
}

fn report_delete(app: &mut PhotocraftApp, result: Result<(), photocraft_engine::EngineError>) {
    if let Err(error) = result {
        alerts::report_error(app, error.to_string());
        // A control Yes replies with the typed error, not the status text.
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.delete_paths_error = Some(error);
        }
    }
}

impl DeletePaths {
    fn delete(self, app: &mut PhotocraftApp) -> Result<(), photocraft_engine::EngineError> {
        if let Some(error) = self.refusal(app) {
            return Err(error);
        }
        let mut deleted = false;
        let result = self.commands.into_iter().try_for_each(|(cmd, params)| {
            app.run_typed(cmd, params)?;
            deleted = true;
            Ok(())
        });
        if deleted {
            apply(app, PathsEvent::Select(None));
        }
        result
    }

    fn current<'a>(&self, app: &'a PhotocraftApp) -> Option<&'a photocraft_engine::DocState> {
        app.session.active().filter(|st| {
            (st.doc.id, st.revision, st.active_layer) == (self.document, self.revision, self.active) && app.session.document_serial(st.doc.id) == self.opening
        })
    }

    /// Why the deletion cannot run now. A background job is `Disabled`, as the engine reports it for a direct command.
    fn refusal(&self, app: &PhotocraftApp) -> Option<photocraft_engine::EngineError> {
        use photocraft_engine::EngineError;
        let changed = || EngineError::Other(tl!("The document changed before the path could be deleted.").to_string());
        let Some(st) = self.current(app) else { return Some(changed()) };
        for (cmd, params) in &self.commands {
            if let Some(reason) = app.session.job_conflict_reason(cmd) {
                return Some(EngineError::Disabled((*cmd).to_string(), reason));
            }
            if *cmd == "layer.vectorMask.delete" {
                let layer = params["layer"].as_u64().and_then(|id| st.doc.layer(LayerId(id))).filter(|layer| layer.vector_mask.is_some());
                let Some(layer) = layer else { return Some(changed()) };
                if layer.locks.all {
                    return Some(EngineError::Other(format!("layer \"{}\" is locked", layer.name)));
                }
            }
        }
        None
    }
}

/// Check the whole selection before an automated Yes closes the question or deletes any path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn authorize_delete(app: &PhotocraftApp, id: craft::ui::dialog::DialogId) -> Result<(), photocraft_engine::EngineError> {
    let Some(asked) = alerts::prompt_tag::<DeletePaths>(app).filter(|_| alerts::prompt_tagged::<DeletePaths>(app) == Some(id)) else { return Ok(()) };
    if let Some(error) = asked.refusal(app) {
        return Err(error);
    }
    if let Some(authorize) = &app.services.automation_command {
        for (command, params) in &asked.commands {
            authorize(command, params)?;
        }
    }
    Ok(())
}

pub(crate) fn answer_delete(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<DeletePaths>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        let deleted = asked.delete(app);
        report_delete(app, deleted);
    } else if asked.playing && asked.current(app).is_some() {
        timeline_ui::resume(app, ctx.input(|i| i.time));
    }
    true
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
    let selected = app.ui.selected_path.as_deref();
    let rows: Vec<FwRow<PathRef>> = keyed_rows(&doc, st.active_layer)
        .into_iter()
        .map(|(key, entry)| {
            let kind = kind_of(&entry);
            let name = if entry.kind == PathRow::Work { tl!("Work Path").to_string() } else { entry.name.clone() };
            let symmetry = is_active_symmetry(st, &key);
            let engine_name = name_of(&doc, &key);
            let matches_saved_layer = selected != Some("layer") || is_saved_layer(&doc, &key) == app.ui.selected_path_saved;
            let mut row = FwRow::new(key, kind, name, outline(&entry.path));
            row.selected = selected.is_some() && selected == engine_name.as_deref() && matches_saved_layer;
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
