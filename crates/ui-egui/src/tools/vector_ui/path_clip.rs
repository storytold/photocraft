//! Edit › Copy / Cut / Paste for path components (Photoshop's Path Selection clipboard):
//! while the Path Selection tool has components selected, the Edit menu's Copy and Cut take
//! those components onto the engine's path clipboard and Paste lays them down in place, as
//! the reference application pastes path components — appended to the path selected in the
//! Paths panel, or, with no row selected there, back into the path the components came from.
//! An explicit `center` places them at that point instead, and a new saved path "Pasted Path"
//! appears when the components cannot go back where they came from (another document, a
//! source path that is gone). The Edit commands and shortcuts (⌘C/X/V) keep their ids: this
//! intercepts them in `PhotocraftApp::run` before the engine dispatch, so menus, the canvas
//! context menu, agents and MCP all agree.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::path_components;
use crate::tools::vector_ui::paths_panel::{PathRow, path_rows, selected_ref, selection_is_gone};

/// The live component selection as copy/cut address it: the engine's target params for the
/// selected path plus every subpath of each selected component (a `PathOp::Join` subpath
/// belongs to its component, so it is included), and the path the components belong to.
/// `None` with no components selected, another tool active, or a selection gone stale.
pub(crate) fn live_selection(app: &PhotocraftApp) -> Option<(PathRef, Value)> {
    let (r, path, heads) = path_components::selected(app)?;
    let components = path.components();
    let subpaths: Vec<usize> =
        heads.iter().flat_map(|h| components.iter().find(|c| c.start == *h).map(|c| c.clone().collect::<Vec<_>>()).unwrap_or_default()).collect();
    if subpaths.is_empty() {
        return None;
    }
    let mut params = r.params(app);
    if let Some(o) = params.as_object_mut() {
        o.insert("subpaths".into(), json!(subpaths));
    }
    Some((r, params))
}

/// The path a name stands for when the path commands read it as another path: "work" in any
/// spelling is the work path, "layer" the active layer's path. A saved path carrying such a
/// name has no address of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reserved {
    /// "work" in any spelling: the work path.
    Work,
    /// "layer": the active layer's path.
    Layer,
}

/// The path the name stands for, as the path commands read it.
fn reserved_name(name: &str) -> Option<Reserved> {
    if photocraft_engine::vector_cmds::is_work(Some(name)) {
        Some(Reserved::Work)
    } else if name == "layer" {
        Some(Reserved::Layer)
    } else {
        None
    }
}

/// The path the name stands for, as the commands say it.
fn taken_by(reserved: Reserved) -> &'static str {
    match reserved {
        Reserved::Work => "the work path",
        Reserved::Layer => "the active layer's path",
    }
}

/// Whether the path a command works on is the path a reserved name stands for.
fn stands_for(target: PathRef, reserved: Reserved) -> bool {
    matches!((target, reserved), (PathRef::Work, Reserved::Work) | (PathRef::Layer(_) | PathRef::TypePath(_), Reserved::Layer))
}

/// The saved row the Paths panel has selected, when its name stands for another path: the canvas
/// edits the path the name stands for, so a command on it would work on that path while the
/// panel shows the saved row.
///
/// The row must still be there: a deleted row leaves the selection's identity behind, and
/// refusing on that stale identity would refuse a copy of components that have nothing to do
/// with the row that is gone (review on #10482).
fn reserved_selected_row(app: &PhotocraftApp) -> Option<(String, Reserved)> {
    if !matches!(app.ui.selected_path_ref, Some(PathRef::Saved(_))) {
        return None;
    }
    let name = app.ui.selected_path.as_deref()?;
    let doc = &app.session.active()?.doc;
    if selection_is_gone(doc, Some(name), app.ui.selected_path_ref) {
        return None;
    }
    Some((name.to_owned(), reserved_name(name)?))
}

/// The name of the saved path at `index` in the active document.
fn saved_name(app: &PhotocraftApp, index: usize) -> Option<String> {
    app.session.active().and_then(|st| st.doc.paths.get(index)).map(|p| p.name.clone())
}

/// What the Paths panel's selection addresses.
enum PanelTarget {
    /// No row is selected: the paste becomes a new saved path.
    None,
    /// The row addresses a path, as the engine's path commands address it.
    Path(Value),
    /// The selection names a saved path that the path commands read as another path: the
    /// components would land in that one instead, so the paste is refused.
    Ambiguous {
        /// The saved path's name.
        name: String,
        /// The path the name stands for.
        taken_by: &'static str,
    },
}

/// The Paths panel's explicit selection — where Edit › Paste puts the copied components, as
/// in Photoshop: an existing Work Path / layer-path / saved-path row, as the engine's path
/// commands address it. [`PanelTarget::None`] when nothing (or a stale row) is selected, so
/// the paste becomes a new saved "Pasted Path" instead.
///
/// A saved path may carry a name the path commands resolve to another path — "work" in any
/// spelling, "layer" — and then the name alone does not say which row was picked: the
/// panel's row says it. The work path and the layer's path stay addressable under their
/// names; a saved path with such a name has no address of its own, and the paste is refused.
fn panel_target(app: &PhotocraftApp) -> PanelTarget {
    let Some(st) = app.session.active() else { return PanelTarget::None };
    let Some(sel) = app.ui.selected_path.as_deref() else { return PanelTarget::None };
    // A saved row that is gone (its path was deleted) leaves the name behind: the name alone
    // must not resolve to another path — a saved path named "layer" would land in the active
    // layer's path — so the selection means no destination.
    if selection_is_gone(&st.doc, Some(sel), app.ui.selected_path_ref) {
        return PanelTarget::None;
    }
    let rows = path_rows(&st.doc, st.active_layer);
    let work = photocraft_engine::vector_cmds::is_work(Some(sel));
    let layer = sel == "layer";
    match selected_ref(&st.doc, Some(sel), app.ui.selected_path_ref) {
        // The saved row. A name the path commands read as another path has no address of its
        // own: the components would land in the work path or in the active layer's path
        // instead, so the paste is refused.
        Some(PathRef::Saved(_)) => {
            if let Some(reserved) = reserved_name(sel) {
                return PanelTarget::Ambiguous { name: sel.to_owned(), taken_by: taken_by(reserved) };
            }
            PanelTarget::Path(json!({"name": sel}))
        }
        // The Work Path row and the layer's path row keep their names: they stay addressable
        // even when a saved path carries the same name.
        Some(PathRef::Work) => match rows.iter().any(|r| r.kind == PathRow::Work) {
            true => PanelTarget::Path(json!({"name": "work"})),
            false => PanelTarget::None,
        },
        Some(PathRef::Layer(_)) | Some(PathRef::TypePath(_)) => match rows.iter().any(|r| r.kind == PathRow::Layer) {
            true => PanelTarget::Path(json!({"name": "layer"})),
            false => PanelTarget::None,
        },
        // No row identity (a restored session, a programmatic selection, the Pen's own path):
        // the name is all there is, and it resolves as the path commands resolve it.
        None | Some(PathRef::Pen) => {
            if work {
                return match rows.iter().any(|r| r.kind == PathRow::Work) {
                    true => PanelTarget::Path(json!({"name": "work"})),
                    false => PanelTarget::None,
                };
            }
            if layer {
                return match rows.iter().any(|r| r.kind == PathRow::Layer) {
                    true => PanelTarget::Path(json!({"name": "layer"})),
                    false => PanelTarget::None,
                };
            }
            match rows.iter().any(|r| r.kind == PathRow::Saved && r.name == sel) {
                true => PanelTarget::Path(json!({"name": sel})),
                false => PanelTarget::None,
            }
        }
    }
}

/// The document coordinates of the active view's centre: where Photoshop centres a pasted path.
/// Edit › Copy/Cut/Paste for path components; `None` = not this context, dispatch as usual.
pub(crate) fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // The intercept only takes the plain menu/shortcut form: explicit params address the
    // command elsewhere (a mask, a channel, a layer), and a live component selection must not
    // redirect a caller's request (review on #10482).
    let plain = params.as_object().map_or(params.is_null(), |o| o.is_empty());
    match id {
        "edit.copy" | "edit.cut" if plain => {
            let (target, params) = live_selection(app)?;
            // A saved path whose name the path commands read as another path has no address of
            // its own: the copy would take that path's geometry and the cut would remove the
            // component there. The command is refused instead of taking the wrong path.
            if let PathRef::Saved(i) = target
                && let Some(name) = saved_name(app, i)
                && let Some(reserved) = reserved_name(&name)
            {
                return Some(Err(format!("the saved path \"{name}\" cannot be addressed: the path commands read that name as {}", taken_by(reserved))));
            }
            // The panel's saved row can carry such a name while the canvas edits the path the
            // name stands for: the copy would take that path's geometry while the panel shows
            // the saved row. The command is refused there too.
            if let Some((name, reserved)) = reserved_selected_row(app)
                && stands_for(target, reserved)
            {
                return Some(Err(format!("the saved path \"{name}\" cannot be addressed: the path commands read that name as {}", taken_by(reserved))));
            }
            let cmd = if id == "edit.copy" { "path.copy" } else { "path.cut" };
            let r = app.run(cmd, params);
            if r.is_ok() && cmd == "path.cut" {
                // The indices addressed the path as it was; the cut changed it.
                crate::direct_select::cancel_stale(app);
            }
            Some(r)
        }
        // A path clip pastes into the active document only; with none open the OS clipboard
        // (a new document from its image) is the only route, as usual. `as` (Paste As: pixels,
        // path, shape) and an explicit `target` address the paste elsewhere and pass through.
        // The pixel-only placement and target options belong to the ordinary paste as well:
        // the path command does not know them, so such a request takes the normal route and
        // imports the newer image. The path's own options — `center`, an explicit `name`,
        // `layer` — stay with the path paste.
        "edit.paste"
            if app.session.path_clipboard.is_some()
                && app.session.active().is_some()
                && params.get("target").is_none()
                && params.get("as").is_none()
                && ["inPlace", "clampToCanvas", "document", "layers", "viewportCenter"].iter().all(|key| params.get(key).is_none()) =>
        {
            // Photoshop pastes path components in place; an explicit centre still wins (the
            // engine defaults to in place, so the params pass through unchanged).
            let mut p = params.clone();
            // A null request is an empty request: the panel's target must still be merged
            // into it, or the paste would go to the path the components came from.
            if p.is_null() {
                p = json!({});
            }
            // Photoshop pastes into the path selected in the Paths panel; with nothing selected
            // there the components go back to the path they came from, in place, and a new saved
            // "Pasted Path" (selected afterwards) appears when they cannot go back there.
            //
            // An explicit destination wins: the panel's selection is only the target when the
            // caller named none — and only then is an ambiguous row refused, because the
            // paste would land in the path the name stands for.
            let target = match panel_target(app) {
                PanelTarget::None => None,
                PanelTarget::Path(t) => Some(t),
                PanelTarget::Ambiguous { name, taken_by } if p.get("name").is_none() => {
                    return Some(Err(format!("the saved path \"{name}\" cannot be addressed: the path commands read that name as {taken_by}")));
                }
                PanelTarget::Ambiguous { .. } => None,
            };
            // An explicit destination wins: the panel's selection is only the target when the
            // caller named none.
            if let (Some(o), Some(t)) = (p.as_object_mut(), target.as_ref().and_then(Value::as_object))
                && !o.contains_key("name")
            {
                o.extend(t.clone());
            }
            let r = app.run("path.paste", p);
            if target.is_none()
                && let Ok(result) = &r
                && let Some(name) = result.get("name").and_then(Value::as_str)
            {
                // Photoshop selects the pasted path in the Paths panel.
                app.select_path(Some(name));
            }
            Some(r)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    //! Edit › Copy/Cut/Paste for path components: the engine clipboard (`path_clip_cmds`) plus
    //! this intercept's routing — selected-component copy, cut with one undo step, Paste into
    //! the panel-selected path, else a new saved "Pasted Path".

    use photocraft_doc::{LayerContent, LayerId};
    use serde_json::json;

    use crate::PhotocraftApp;
    use crate::canvas::{ToolEvent, tool_event};
    use crate::direct_select::PathRef;
    use crate::state::Tool;
    use craft::draw::ui::VectorMode;

    /// A fresh app with a 200×200 document, drawing shapes with the Pen.
    fn app() -> PhotocraftApp {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        *app
    }

    /// One Pen click at `(x, y)`.
    fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
        tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
    }

    /// A closed square with the Pen, from `(x, y)` with side `side`; the closing click lands on
    /// the first anchor exactly, so it closes at any zoom (a half-unit offset can sit outside
    /// the click-to-close tolerance on small shapes).
    fn square(app: &mut PhotocraftApp, x: f64, y: f64, side: f64) {
        for (dx, dy) in [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side), (0.0, 0.0)] {
            click(app, x + dx, y + dy);
        }
    }

    /// The active layer as its `(id, shape layer)`; panics on any other layer.
    fn shape(app: &PhotocraftApp) -> (LayerId, photocraft_doc::ShapeLayer) {
        let st = app.session.active().unwrap();
        let id = st.active_layer.unwrap();
        match &st.doc.layer(id).unwrap().content {
            LayerContent::Shape(sh) => (id, sh.clone()),
            _ => panic!("not a shape layer"),
        }
    }

    /// The saved path named `name`, cloned.
    fn saved(app: &PhotocraftApp, name: &str) -> Option<photocraft_doc::Path> {
        app.session.active().unwrap().doc.paths.iter().find(|p| p.name == name).map(|p| p.path.clone())
    }

    /// The index of the saved path named `name`: the row the Paths panel knows it by.
    fn saved_index(app: &PhotocraftApp, name: &str) -> usize {
        app.session.active().unwrap().doc.paths.iter().position(|p| p.name == name).expect("the saved path")
    }

    /// Two squares on one shape layer, the inner one selected with the black arrow.
    fn two_squares_inner_selected() -> (PhotocraftApp, LayerId) {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 120.0);
        app.ui.tool_options.pen_path_op = "combine".into();
        square(&mut app, 60.0, 60.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        let (id, _) = shape(&app);
        (app, id)
    }

    #[test]
    fn copy_pastes_the_selected_component_as_pasted_path() {
        let (mut app, id) = two_squares_inner_selected();
        // Edit › Copy routes to the path clipboard (the pixel clipboard is replaced)…
        app.run("edit.copy", json!({})).unwrap();
        let clip = app.session.path_clipboard.as_ref().expect("the component is on the path clipboard");
        assert_eq!(clip.path.subpaths.len(), 1);
        assert_eq!(clip.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(60.0, 60.0));
        assert!(app.session.clipboard.is_none(), "a path clip replaces the pixel clip");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "copy leaves the shape alone");
        // …and Edit › Paste lays it down as "Pasted Path": the component's centre (80, 80)
        // lands on the paste centre (100, 100). The drawn shape's "layer" row is deselected
        // first (a user clicks the panel's empty area): with no Paths panel row selected the
        // paste becomes a new saved path.
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [100.0, 100.0]})).unwrap();
        let pasted = saved(&app, "Pasted Path").expect("the pasted path");
        assert_eq!(pasted.subpaths.len(), 1);
        assert_eq!(pasted.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(80.0, 80.0));
        assert_eq!(app.ui.selected_path.as_deref(), Some("Pasted Path"), "Photoshop selects the pasted path");
        assert_eq!(shape(&app).0, id);
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the shape is untouched");
        // Another untargeted paste keeps the first path and selects the new numbered one.
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [120.0, 100.0]})).unwrap();
        assert!(saved(&app, "Pasted Path").is_some(), "the earlier paste survives");
        assert!(saved(&app, "Pasted Path 2").is_some(), "the second paste has a unique name");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Pasted Path 2"), "the panel selects the new path");
    }

    #[test]
    fn paste_appends_into_the_panel_selected_path() {
        let (mut app, _) = two_squares_inner_selected();
        // Copy first, then pick the paste's target in the Paths panel: the component selection
        // belongs to the panel row it was made on, so the switch comes after the copy.
        app.run("edit.copy", json!({})).unwrap();
        app.run("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}}))
            .unwrap();
        app.ui.selected_path = Some("Sister".into());
        // Paste lands in the panel-selected "Sister": appended at the paste centre, no new
        // saved path, and the panel selection stays.
        app.run("edit.paste", json!({"center": [100.0, 100.0]})).unwrap();
        let sister = saved(&app, "Sister").unwrap();
        assert_eq!(sister.subpaths.len(), 2, "the copied component appended to the selected path");
        assert_eq!(sister.subpaths[1].knots[0].anchor, photocraft_geom::Point::new(80.0, 80.0));
        assert!(saved(&app, "Pasted Path").is_none(), "a targeted paste creates no saved path");
        assert_eq!(app.ui.selected_path.as_deref(), Some("Sister"), "the panel selection stays");
    }

    #[test]
    fn cut_takes_the_component_in_one_undoable_step() {
        let (mut app, _) = two_squares_inner_selected();
        let steps = app.session.active().unwrap().history.past_len();
        app.run("edit.cut", json!({})).unwrap();
        assert_eq!(shape(&app).1.path.subpaths.len(), 1, "the cut component left the shape");
        assert!(app.session.path_clipboard.is_some(), "and landed on the clipboard");
        assert!(app.ui.direct_selection.anchors.is_empty(), "the cut cleared the selection");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one history step");
        assert!(app.session.undo());
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "undo restores the cut component");
    }

    /// The intercept only takes the plain Edit › Copy/Cut: an explicit target (here a colour
    /// channel) keeps its own dispatch — a selected component must not redirect the request.
    #[test]
    fn copy_with_explicit_params_keeps_its_pixel_target() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({"target": {"color": 0}})).unwrap();
        assert!(app.session.path_clipboard.is_none(), "the component was not hijacked");
        assert!(app.session.clipboard.is_some(), "the channel copied as a pixel clip");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the shape is untouched");
    }

    /// The keyboard route, as a person's ⌘C/⌘V takes it: the modifier goes down first (the
    /// frames between switch the overlay to Direct Selection's look), then C fires Edit › Copy,
    /// which the intercept routes to the component clipboard, not the pixel copy — and V pastes
    /// the component back into its own path, in place, with no view centre injected on the way.
    #[test]
    fn the_cmd_c_keystroke_copies_the_component() {
        let (mut app, id) = two_squares_inner_selected();
        crate::canvas::testing::modifiers(&mut app, egui::Modifiers::COMMAND);
        crate::canvas::testing::key(&mut app, egui::Key::C, egui::Modifiers::COMMAND);
        assert!(app.session.path_clipboard.is_some(), "⌘C took the component onto the path clipboard");
        crate::canvas::testing::key(&mut app, egui::Key::V, egui::Modifiers::COMMAND);
        let sh = shape(&app).1;
        assert_eq!(sh.path.subpaths.len(), 3, "⌘V returned the component to its path");
        assert_eq!(sh.path.subpaths[2].knots[0].anchor, photocraft_geom::Point::new(60.0, 60.0), "in place, not view-centred");
        assert_eq!(shape(&app).0, id);
        assert!(saved(&app, "Pasted Path").is_none(), "no new saved path on the keyboard route");
    }

    /// Paste As (`as`: pixels/path/shape) and explicit params keep their own dispatch even with a
    /// path clip set: the one-clipboard paste intercept only takes the plain paste.
    #[test]
    fn paste_as_routes_past_the_path_clipboard() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]}})).unwrap();
        app.run("path.copy", json!({"name": "work", "subpaths": [0]})).unwrap();
        assert!(app.session.path_clipboard.is_some());
        // Paste As with nothing on the OS clipboard: an error about the empty paste, and the
        // path clip untouched — the request was not rerouted to path.paste.
        assert!(app.run("edit.paste", json!({"as": "pixels"})).is_err());
        assert!(app.session.path_clipboard.is_some(), "Paste As leaves the path clip alone");
        assert!(saved(&app, "Pasted Path").is_none(), "no path was pasted");
    }

    /// A pixel clip pastes as pixels even beside a path component selection: the one clipboard
    /// holds the newest kind, and Paste does what matches it (Photoshop pastes the pixels).
    #[test]
    fn a_pixel_clip_pastes_as_pixels_beside_a_path_selection() {
        let (mut app, _) = two_squares_inner_selected();
        // Copy pixels: no component selected, so Edit › Copy takes the layer.
        app.ui.direct_selection = Default::default();
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.clipboard.is_some() && app.session.path_clipboard.is_none(), "the pixel copy replaced the path clip");
        // Select the inner square again, so the paste runs beside a component selection.
        crate::path_components::press(&mut app, [80.0, 80.0], false);
        let (source_id, _) = shape(&app);
        let layers = app.session.active().unwrap().doc.walk().len();
        app.run("edit.paste", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.walk().len(), layers + 1, "the pixel clip pasted as a new layer");
        let source = app.session.active().unwrap().doc.layer(source_id).unwrap();
        let photocraft_doc::LayerContent::Shape(sh) = &source.content else { panic!("the source layer is no longer a shape") };
        assert_eq!(sh.path.subpaths.len(), 2, "no path was touched");
    }
    /// A selected component's joined subpath copies and pastes with it: live_selection expands
    /// the component to all its subpaths, PathOp::Join included (review on #10482).
    #[test]
    fn a_joined_component_copies_and_pastes_whole() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 120.0);
        app.ui.tool_options.pen_path_op = "combine".into();
        square(&mut app, 60.0, 60.0, 40.0);
        let (id, _) = shape(&app);
        // Join the inner square to the outer: one component spanning both subpaths.
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        app.run(
            "shape.edit",
            json!({"layer": id.0, "path": {"subpaths": [
                {"closed": true, "knots": [k(20.0, 20.0), k(140.0, 20.0), k(140.0, 140.0), k(20.0, 140.0)]},
                {"closed": true, "op": "join", "knots": [k(60.0, 60.0), k(100.0, 60.0), k(100.0, 100.0), k(60.0, 100.0)]},
            ]}}),
        )
        .unwrap();
        app.ui.tool = Tool::PathSelection;
        // Press between the squares: even-odd counts the outer subpath only there (the join's
        // interior cancels out), so the hit lands on the one component spanning both.
        crate::path_components::press(&mut app, [50.0, 50.0], false);
        assert_eq!(crate::path_components::selected(&app).map(|(.., heads)| heads), Some(vec![0]), "the joined component is one");
        app.run("edit.copy", json!({})).unwrap();
        let clip = app.session.path_clipboard.as_ref().expect("the component is on the path clipboard");
        assert_eq!(clip.path.subpaths.len(), 2, "the joined component copies both subpaths");
        app.ui.selected_path = None;
        app.run("edit.paste", json!({"center": [100.0, 50.0]})).unwrap();
        let pasted = saved(&app, "Pasted Path").expect("the pasted path");
        assert_eq!(pasted.subpaths.len(), 2, "and pastes whole");
        assert_eq!(pasted.components().len(), 1, "the pasted component stays one component");
    }

    /// With no explicit centre or panel row, Paste returns the component to the path it was
    /// copied from, in place, as Photoshop pastes path components: the shape gains a duplicate
    /// of the component at the original coordinates, and no saved path appears — wherever the
    /// view is panned.
    #[test]
    fn paste_without_a_centre_returns_the_component_to_its_path_in_place() {
        let (mut app, id) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        app.sync_views();
        {
            let v = &mut app.ui.views[0];
            v.zoom = 1.0;
            v.center = [60.0, 40.0];
            v.clear_pending();
        }
        app.ui.selected_path = None;
        app.run("edit.paste", json!({})).unwrap();
        let sh = shape(&app).1;
        assert_eq!(sh.path.subpaths.len(), 3, "the copy appended to the same path");
        let anchors: Vec<_> = sh.path.subpaths[2].knots.iter().map(|k| k.anchor).collect();
        assert_eq!(
            anchors,
            vec![
                photocraft_geom::Point::new(60.0, 60.0),
                photocraft_geom::Point::new(100.0, 60.0),
                photocraft_geom::Point::new(100.0, 100.0),
                photocraft_geom::Point::new(60.0, 100.0),
            ],
            "in place: the copied component's coordinates, not the view centre"
        );
        assert!(saved(&app, "Pasted Path").is_none(), "no new saved path");
        assert_eq!(shape(&app).0, id, "still the same layer");
    }

    /// A Paste As request rejected by the engine must not read the operating system clipboard:
    /// the import would clear the path clip as a side effect of a request that fails anyway.
    #[test]
    fn invalid_paste_as_requests_leave_the_path_clip_alone() {
        let mut app = app();
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = VectorMode::Shape;
        square(&mut app, 20.0, 20.0, 50.0);
        let (id, _) = shape(&app);
        app.run("path.copy", json!({"name": "layer", "layer": id.0, "subpaths": [0]})).unwrap();
        assert!(app.session.path_clipboard.is_some());
        let err = app.run("edit.paste", json!({"as": "bogus"})).unwrap_err();
        assert!(err.contains("`as` must be"), "{err}");
        for params in [
            json!({"as": "pixels", "inPlace": true}),
            json!({"as": "pixels", "clampToCanvas": false}),
            json!({"as": "pixels", "document": 1}),
            json!({"as": "pixels", "layer": 1}),
            json!({"as": "pixels", "layers": [1]}),
            json!({"as": "pixels", "path": "work"}),
            json!({"as": "pixels", "target": "mask"}),
        ] {
            let err = app.run("edit.paste", params.clone()).unwrap_err();
            assert!(err.contains("explicit Paste"), "{params}: {err}");
            assert!(app.session.path_clipboard.is_some(), "{params}: the rejected command must not clear the path clip");
        }
    }

    /// A null request is an empty request: the Paths panel's selection still decides where the
    /// paste goes, as it does for `{}`.
    #[test]
    fn a_null_paste_request_pastes_into_the_panel_selected_path() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some(), "the component is on the path clipboard");
        app.run("path.set", json!({"name": "Sister", "path": {"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]}})).unwrap();
        app.ui.selected_path = Some("Sister".into());
        app.run("edit.paste", serde_json::Value::Null).unwrap();
        assert_eq!(saved(&app, "Sister").unwrap().subpaths.len(), 2, "the panel's path received the component");
    }

    /// An explicit destination wins over the Paths panel's selection: the caller named the path.
    #[test]
    fn an_explicit_paste_destination_wins_over_the_panel_selection() {
        let mut app = app();
        square(&mut app, 20.0, 20.0, 40.0);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        app.run("edit.copy", json!({})).unwrap();
        let rect = json!({"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]});
        app.run("path.set", json!({"name": "Sister", "path": rect})).unwrap();
        app.run("path.set", json!({"name": "Destination", "path": rect})).unwrap();
        app.ui.selected_path = Some("Sister".into());
        app.run("edit.paste", json!({"name": "Destination"})).unwrap();
        assert_eq!(saved(&app, "Destination").unwrap().subpaths.len(), 2, "the named path received the component");
        assert_eq!(saved(&app, "Sister").unwrap().subpaths.len(), 1, "the panel's path did not");
    }

    /// A paste without a document is refused — and the path clip survives it.
    #[test]
    fn a_refused_paste_keeps_the_path_clip() {
        let mut app = app();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[20, 20], [60, 20], [60, 60], [20, 60]]}]}})).unwrap();
        app.run("path.copy", json!({"name": "work", "subpaths": [0]})).unwrap();
        app.run("file.closeAll", json!({})).unwrap();
        assert!(app.session.active().is_none(), "no document is open");
        assert!(app.run("edit.paste", json!({})).is_err(), "the paste without a document is refused");
        assert!(app.session.path_clipboard.is_some(), "the refused paste kept the path clip");
    }

    /// A saved path named "layer" (a PSD can carry one) has no address of its own: the path
    /// commands read that name as the active layer's path. The paste is refused instead of
    /// landing in the layer.
    #[test]
    fn a_saved_path_named_layer_is_refused() {
        let (mut app, id) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some(), "the component is on the path clipboard");
        // A saved path named "layer", as a PSD can carry: the path commands cannot address it.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "layer".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (150.0, 20.0),
                        (190.0, 20.0),
                        (190.0, 60.0),
                        (150.0, 60.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "layer")));
        let r = app.run("edit.paste", json!({}));
        assert!(r.is_err(), "the ambiguous paste is refused: {r:?}");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the layer's path is untouched");
        assert_eq!(shape(&app).0, id);
        assert!(app.session.path_clipboard.is_some(), "the path clip survives the refusal");
    }

    /// A pixel-only placement option belongs to the ordinary paste: the path command does not
    /// know it, so the request takes the normal route and not the path's.
    #[test]
    fn a_viewport_center_request_stays_on_the_pixel_route() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        app.ui.selected_path = None;
        // The request names a pixel placement: the path paste does not take it.
        let r = app.run("edit.paste", json!({"viewportCenter": [100.0, 100.0]}));
        assert!(r.is_err(), "there is nothing to paste as pixels: {r:?}");
        assert_eq!(shape(&app).1.path.subpaths.len(), 2, "the shape is untouched");
        assert!(saved(&app, "Pasted Path").is_none(), "no path was pasted");
        assert!(app.session.path_clipboard.is_some(), "the path clip is untouched");
    }

    /// A saved path named like the work path has no address of its own: the path commands
    /// read that name (in any spelling) as the work path, so the paste would land there
    /// instead of in the path the row names.
    #[test]
    fn a_saved_path_named_work_is_refused() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        // A saved path named "WORK", as a PSD can carry beside the work path.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "WORK".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        app.ui.selected_path = Some("WORK".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "WORK")));
        let r = app.run("edit.paste", json!({}));
        assert!(r.is_err(), "the ambiguous paste is refused: {r:?}");
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 1, "the work path is untouched");
        assert!(app.session.path_clipboard.is_some(), "the path clip survives the refusal");
    }

    /// An explicit destination wins over the panel's selection: the ambiguous row is refused
    /// only when the caller named no path itself.
    #[test]
    fn an_explicit_destination_wins_over_an_ambiguous_row() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        // A saved path named "layer", as a PSD can carry: the path commands cannot address it.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "layer".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (150.0, 20.0),
                        (190.0, 20.0),
                        (190.0, 60.0),
                        (150.0, 60.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "layer")));
        // The same row refuses a plain paste: the components would land in the layer.
        assert!(app.run("edit.paste", json!({})).is_err(), "the plain paste into the ambiguous row is refused");
        let rect = json!({"subpaths": [{"closed": true, "knots": [[5, 5], [15, 5], [15, 15], [5, 15]]}]});
        app.run("path.set", json!({"name": "Destination", "path": rect})).unwrap();
        // The paste names its destination: the panel's row is not its target and does not
        // refuse it.
        app.run("edit.paste", json!({"name": "Destination"})).unwrap();
        assert_eq!(saved(&app, "Destination").unwrap().subpaths.len(), 2, "the named path received the component");
    }

    /// A saved path named "work" beside the work path: the Paths panel's Work Path row stays the
    /// paste's target, while the saved row with that name has no address of its own and is
    /// refused (review on #10482).
    #[test]
    fn the_work_path_row_stays_addressable_beside_a_saved_path_named_work() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        // The work path…
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        // …and a saved path named "work" beside it, as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "work".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel's Work Path row: the selection means that row, not the saved path.
        app.ui.selected_path = Some("work".into());
        app.ui.selected_path_ref = Some(PathRef::Work);
        app.run("edit.paste", json!({})).unwrap();
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 2, "the copied component landed in the work path");
        assert_eq!(saved(&app, "work").unwrap().subpaths.len(), 1, "the saved path is untouched");
        // The saved row with that name has no address of its own: the paste is refused.
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "work")));
        assert!(app.run("edit.paste", json!({})).is_err(), "the ambiguous paste is refused");
        assert_eq!(saved(&app, "work").unwrap().subpaths.len(), 1, "the saved path is still untouched");
    }

    /// A saved row that moved keeps its kind: the saved path named "work" is still that saved
    /// path when a path before it is deleted and the row has another index now, so the paste into
    /// it is refused instead of landing in the work path the name stands for (review on #10482).
    #[test]
    fn a_saved_row_that_moved_keeps_its_kind() {
        let (mut app, _) = two_squares_inner_selected();
        app.run("edit.copy", json!({})).unwrap();
        // The work path…
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        // …a saved path before the saved path named "work"…
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "First".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (120.0, 20.0),
                        (140.0, 20.0),
                        (140.0, 40.0),
                        (120.0, 40.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // …and the saved path named "work" beside it, as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "work".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the saved "work" row.
        app.ui.selected_path = Some("work".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "work")));
        // A path before it is deleted: the row moves to the first index, and the selection still
        // means the row it was made on.
        app.session
            .edit("Delete path", |doc, _| {
                doc.paths.retain(|p| p.name != "First");
                Ok(())
            })
            .unwrap();
        // The paste into that row is still refused: the saved path named "work" has no address of
        // its own, and the work path must not take the components.
        assert!(app.run("edit.paste", json!({})).is_err(), "the ambiguous paste is refused");
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 1, "the work path is untouched");
        assert_eq!(saved(&app, "work").unwrap().subpaths.len(), 1, "the saved path is untouched");
    }

    /// A saved path named like the work path has no address of its own: the copy is refused
    /// instead of taking the work path's geometry, and the cut does not remove the component
    /// there (review on #10482).
    #[test]
    fn a_copy_of_a_saved_path_named_like_the_work_path_is_refused() {
        let mut app = app();
        // The work path…
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[120, 120], [180, 120], [180, 180], [120, 180]]}]}}))
            .unwrap();
        // …and a saved path named "WORK" beside it, as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "WORK".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the saved row, and the Path Selection edits that path.
        app.ui.selected_path = Some("WORK".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "WORK")));
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        // The copy is refused: the name reads as the work path, and the copy would take its
        // geometry.
        let err = app.run("edit.copy", json!({})).unwrap_err();
        assert!(err.contains("cannot be addressed"), "{err}");
        assert!(app.session.path_clipboard.is_none(), "nothing was copied");
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 1, "the work path is untouched");
        // The cut is refused as well: it would remove the component from the work path.
        assert!(app.run("edit.cut", json!({})).is_err(), "the cut is refused");
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 1, "the work path is untouched");
    }

    /// A saved row that was deleted leaves its name behind: the name must not resolve to another
    /// path — a saved path named "layer" would land in the active layer's path — but the paste
    /// goes back to the path the components came from (review on #10482).
    #[test]
    fn a_deleted_saved_row_does_not_resolve_to_another_path() {
        let mut app = app();
        // The work path…
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        // …and a shape layer, whose path the name "layer" stands for.
        square(&mut app, 20.0, 20.0, 40.0);
        // A saved path named "layer", as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "layer".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (120.0, 120.0),
                        (160.0, 120.0),
                        (160.0, 160.0),
                        (120.0, 160.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the work path, and the Path Selection copies its component.
        app.ui.selected_path = Some("work".into());
        app.ui.selected_path_ref = Some(PathRef::Work);
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [170.0, 40.0], false);
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some(), "the work path's component is on the clipboard");
        // The panel selects the saved "layer" row, which is then deleted: the name it carried is
        // left behind.
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "layer")));
        app.session
            .edit("Delete path", |doc, _| {
                doc.paths.retain(|p| p.name != "layer");
                Ok(())
            })
            .unwrap();
        // The paste goes back to the work path the component came from, not into the layer.
        app.run("edit.paste", json!({})).unwrap();
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 2, "the component went back to the work path");
        assert_eq!(shape(&app).1.path.subpaths.len(), 1, "the layer's path is untouched");
    }

    /// A saved path named exactly like the work path has no address of its own: the canvas edits
    /// the work path itself, so a copy would take its geometry while the panel shows the saved
    /// row — the command is refused instead (review on #10482).
    #[test]
    fn a_copy_beside_a_saved_row_named_work_is_refused() {
        let mut app = app();
        // The work path…
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 20], [190, 20], [190, 60], [150, 60]]}]}})).unwrap();
        // …and a saved path named exactly "work" beside it, as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "work".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the saved row; the canvas edits the work path (the name stands for it).
        app.ui.selected_path = Some("work".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "work")));
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [170.0, 40.0], false);
        // The copy is refused: the saved row the panel shows has no address.
        let err = app.run("edit.copy", json!({})).unwrap_err();
        assert!(err.contains("cannot be addressed"), "{err}");
        assert!(app.session.path_clipboard.is_none(), "nothing was copied");
        let work = app.session.active().unwrap().doc.work_path.clone().expect("the work path");
        assert_eq!(work.subpaths.len(), 1, "the work path is untouched");
    }

    /// The same for a saved path named "layer" beside the layer's path: the canvas edits the
    /// layer's path (the name stands for it), so a copy would take its geometry while the panel
    /// shows the saved row (review on #10482).
    #[test]
    fn a_copy_beside_a_saved_row_named_layer_is_refused() {
        let mut app = app();
        // A shape layer, whose path the name "layer" stands for.
        square(&mut app, 20.0, 20.0, 40.0);
        // A saved path named "layer", as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "layer".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (120.0, 120.0),
                        (160.0, 120.0),
                        (160.0, 160.0),
                        (120.0, 160.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the saved row; the canvas edits the layer's path.
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "layer")));
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        // The copy is refused: the saved row the panel shows has no address.
        let err = app.run("edit.copy", json!({})).unwrap_err();
        assert!(err.contains("cannot be addressed"), "{err}");
        assert!(app.session.path_clipboard.is_none(), "nothing was copied");
        assert_eq!(shape(&app).1.path.subpaths.len(), 1, "the layer's path is untouched");
    }

    /// A saved row that was deleted leaves the identity behind, but there is no row any more:
    /// the copy of the layer's own component must not be refused because of a row that is gone
    /// (review on #10482).
    #[test]
    fn a_copy_after_the_reserved_saved_row_was_deleted_is_not_refused() {
        let mut app = app();
        // A shape layer, whose path the name "layer" stands for.
        square(&mut app, 20.0, 20.0, 40.0);
        // A saved path named "layer", as a PSD can carry.
        app.session
            .edit("Add path", |doc, _| {
                doc.paths.push(photocraft_doc::NamedPath {
                    name: "layer".into(),
                    path: photocraft_doc::Path::new(vec![photocraft_doc::vector::Subpath::polygon(&[
                        (120.0, 120.0),
                        (160.0, 120.0),
                        (160.0, 160.0),
                        (120.0, 160.0),
                    ])]),
                    psd_raw: None,
                    symmetry: None,
                });
                Ok(())
            })
            .unwrap();
        // The panel selects the saved row…
        app.ui.selected_path = Some("layer".into());
        app.ui.selected_path_ref = Some(PathRef::Saved(saved_index(&app, "layer")));
        // …and the row is deleted: the name it carried is left behind.
        app.session
            .edit("Delete path", |doc, _| {
                doc.paths.retain(|p| p.name != "layer");
                Ok(())
            })
            .unwrap();
        // The Path Selection now takes a component of the active shape.
        app.ui.tool = Tool::PathSelection;
        crate::path_components::press(&mut app, [40.0, 40.0], false);
        // The copy goes through: the row the panel showed is gone, so it stands for nothing.
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.path_clipboard.is_some(), "the layer's component is on the clipboard");
        assert_eq!(shape(&app).1.path.subpaths.len(), 1, "the layer's path is untouched");
    }
}
