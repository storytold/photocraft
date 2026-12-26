//! #12703: with the Add Anchor Point tool, ⌫/Delete on a selected anchor removes the anchor and
//! its two segments (a closed subpath opens there), never the active layer.

use egui::Modifiers;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// 800 x 600 on white, pixel layer Red active, saved path Path 1 (a closed corner square)
/// targeted in the Paths panel, the Add Anchor Point tool on.
pub(super) fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::AddAnchorPoint;
    app
}

pub(super) fn path1(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").unwrap().path.clone()
}

pub(super) fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

pub(super) fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

pub(super) fn ctrl_click(app: &mut PhotocraftApp, at: [f64; 2]) {
    testing::click(app, at, Modifiers::COMMAND);
}

/// A key as the canvas gets it: the overlay's session keys first, then the app's key route.
pub(super) fn press(app: &mut PhotocraftApp, key: egui::Key) {
    testing::key(app, key, Modifiers::NONE);
}

pub(super) fn anchors(path: &Path) -> Vec<[f64; 2]> {
    path.subpaths.iter().flat_map(|sp| sp.knots.iter().map(|k| [k.anchor.x, k.anchor.y])).collect()
}

/// #33092: the arrow keys move the anchor a click selected and the one a click just added; the presses are one step.
#[test]
fn arrow_keys_nudge_a_clicked_and_a_just_added_anchor_in_one_step() {
    for (at, knot) in [([300.0, 300.0], 1), ([200.0, 300.0], 1)] {
        let mut app = app();
        testing::click(&mut app, at, Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, knot]], "{at:?}");
        let (start, n) = (anchors(&path1(&app)), steps(&app));
        testing::key(&mut app, egui::Key::ArrowRight, Modifiers::NONE);
        testing::key(&mut app, egui::Key::ArrowDown, Modifiers::SHIFT);
        let mut moved = start.clone();
        moved[knot] = [start[knot][0] + 1.0, start[knot][1] + 10.0];
        assert_eq!(anchors(&path1(&app)), moved, "{at:?}");
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Nudge Path")), "{at:?}");
        assert!(app.session.undo());
        assert_eq!(anchors(&path1(&app)), start, "{at:?}: one Undo takes the run back");
    }
}

#[test]
fn delete_on_a_selected_anchor_removes_it_and_its_segments_not_the_layer() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut app = app();
        let (before, n, count) = (path1(&app), steps(&app), layers(&app));
        ctrl_click(&mut app, [300.0, 500.0]);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 2]], "{key:?}: Ctrl+click selects the anchor");
        press(&mut app, key);
        assert_eq!(layers(&app), count, "{key:?}: every layer is still there");
        let p = path1(&app);
        assert_eq!((p.subpaths.len(), p.subpaths[0].closed), (1, false), "{key:?}: the square opens");
        assert_eq!(anchors(&p), vec![[100.0, 500.0], [100.0, 300.0], [300.0, 300.0]], "{key:?}");
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Delete Anchor Point")), "{key:?}");
        assert!(app.session.undo());
        assert_eq!(path1(&app), before, "{key:?}: Undo restores the closed square");
    }
}

/// #33039: the anchor a click just added is selected, but the keyboard is not on it.
#[test]
fn delete_right_after_adding_an_anchor_removes_that_anchor_not_the_layer() {
    let mut app = app();
    let (n, count) = (steps(&app), layers(&app));
    testing::click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert_eq!((anchors(&path1(&app)).len(), app.ui.direct_selection.anchors.len()), (5, 1), "the click adds an anchor and selects it");
    press(&mut app, egui::Key::Delete);
    assert_eq!(layers(&app), count, "every layer is still there");
    let p = path1(&app);
    assert!(!p.subpaths[0].closed, "the square opens where the anchor was");
    assert_eq!(anchors(&p), vec![[300.0, 300.0], [300.0, 500.0], [100.0, 500.0], [100.0, 300.0]]);
    let st = app.session.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 2, Some("Delete Anchor Point")));
}

#[test]
fn without_a_selected_anchor_delete_edits_the_targeted_path_not_the_layer() {
    // #33040: with only a segment or nothing selected the key edits the targeted path, never the layer.
    for tool in [Tool::AddAnchorPoint, Tool::DeleteAnchorPoint] {
        let mut app = app();
        app.ui.tool = tool;
        let (n, count) = (steps(&app), layers(&app));
        ctrl_click(&mut app, [200.0, 300.0]);
        assert_eq!((app.ui.direct_selection.segment, app.ui.direct_selection.anchors.len()), (Some([0, 0]), 0), "{tool:?}: the top edge");
        press(&mut app, egui::Key::Delete);
        assert_eq!(layers(&app), count, "{tool:?}: every layer is still there");
        let p = path1(&app);
        assert_eq!((p.subpaths[0].closed, anchors(&p).len()), (false, 4), "{tool:?}: only the segment goes");
        assert!(app.session.undo());

        press(&mut app, egui::Key::Delete);
        let st = app.session.active().unwrap();
        assert!(st.doc.paths.is_empty(), "{tool:?}: Path 1 is deleted");
        assert_eq!((st.history.past_len(), st.history.undo_label()), (n + 1, Some("Delete Path")), "{tool:?}");
        assert_eq!(layers(&app), count, "{tool:?}: every layer is still there");
    }
}
