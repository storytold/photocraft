//! #12734: with the Convert Point tool, ⌫/Delete on an anchor selected with ⌘/Ctrl+click removes
//! the anchor and its two segments (a closed subpath opens there), never the active layer.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, saved path Path 1 (a closed corner square)
/// targeted in the Paths panel, the Convert Point tool on.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::ConvertPoint;
    app
}

fn path1(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").unwrap().path.clone()
}

fn layer_names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.name.clone()).collect()
}

fn ctrl_click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::COMMAND);
}

/// A key through the app's frame, as the canvas gets it: the overlay's session keys first, then
/// the app's key route.
fn press(app: &mut PhotocraftApp, key: egui::Key) {
    testing::key(app, key, Modifiers::NONE);
}

fn anchors(path: &Path) -> Vec<[f64; 2]> {
    path.subpaths.iter().flat_map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y])).collect()
}

#[test]
fn delete_on_a_selected_anchor_removes_it_and_its_segments_not_the_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let (before, names) = (path1(&app), layer_names(&app));
        let n = app.session.active().unwrap().history.past_len();
        ctrl_click(&mut app, [300.0, 300.0]);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "{key:?}: Ctrl+click selects the anchor");
        press(&mut app, key);
        assert_eq!(layer_names(&app), names, "{key:?}: every layer is still there");
        let p = path1(&app);
        assert_eq!((p.subpaths.len(), p.subpaths[0].closed), (1, false), "{key:?}: the square opens");
        assert_eq!(anchors(&p), vec![[300.0, 500.0], [100.0, 500.0], [100.0, 300.0]], "{key:?}");
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Delete Anchor Point")), "{key:?}: one step");
        assert!(app.session.undo());
        assert_eq!(path1(&app), before, "{key:?}: Undo restores the closed square");
    }
}

/// #33113: with only a segment or nothing selected the key edits the targeted path, never the layer.
#[test]
fn without_a_selected_anchor_delete_edits_the_targeted_path_not_the_layer() {
    let mut app = app();
    let names = layer_names(&app);
    ctrl_click(&mut app, [200.0, 300.0]);
    assert_eq!((app.ui.direct_selection.segment, app.ui.direct_selection.anchors.len()), (Some([0, 0]), 0), "the top edge");
    press(&mut app, egui::Key::Delete);
    assert_eq!(layer_names(&app), names, "segment: every layer is still there");
    let p = path1(&app);
    assert_eq!((p.subpaths[0].closed, anchors(&p).len()), (false, 4), "only the segment goes");
    assert!(app.session.undo());

    // Converting an anchor selects it; Escape or a click on empty canvas clears that and keeps Path 1 targeted.
    for by_click in [false, true] {
        testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
        testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "a second click on the anchor keeps it selected");
        if by_click {
            testing::click(&mut app, [550.0, 560.0], Modifiers::NONE);
            assert_eq!(app.ui.direct_selection.anchors.len(), 0, "the click on empty canvas deselects");
        } else {
            press(&mut app, egui::Key::Escape);
        }
        press(&mut app, egui::Key::Delete);
        let st = app.session.active().unwrap();
        assert!(st.doc.paths.is_empty(), "by_click {by_click}: Path 1 is deleted");
        assert_eq!(st.history.undo_label(), Some("Delete Path"), "by_click {by_click}");
        assert_eq!(layer_names(&app), names, "by_click {by_click}: every layer is still there");
        assert!(app.session.undo());
        app.ui.selected_path = Some("Path 1".into());
    }
}

/// #33113: the converted anchor is selected but the keyboard can be off the path overlay (after a click in a panel):
/// the key still takes the anchor, not the layer.
#[test]
fn delete_without_the_keyboard_on_the_overlay_removes_the_converted_anchor() {
    let mut app = app();
    let names = layer_names(&app);
    testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
    app.ctx().memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    press(&mut app, egui::Key::Delete);
    assert_eq!(layer_names(&app), names, "every layer is still there");
    assert_eq!(anchors(&path1(&app)), vec![[300.0, 500.0], [100.0, 500.0], [100.0, 300.0]]);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
}

#[test]
fn the_pen_tools_and_path_selection_keep_their_delete() {
    for tool in [Tool::Pen, Tool::FreeformPen, Tool::PathSelection] {
        let mut app = app();
        ctrl_click(&mut app, [300.0, 300.0]);
        app.ui.tool = tool;
        let before = path1(&app);
        press(&mut app, egui::Key::Delete);
        assert_eq!(path1(&app), before, "{tool:?}: no anchor is deleted");
    }
}
