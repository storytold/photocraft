//! #13213: ⌘/Ctrl held with Direct Selection is the temporary Path Selection tool over a path component, as in the
//! reference application.

use egui::Modifiers;
use serde_json::json;

use super::convert_point_history_tests::{added, drag};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const SQUARE: [[f64; 2]; 4] = [[40.0, 40.0], [120.0, 40.0], [120.0, 120.0], [40.0, 120.0]];
const LINE: [[f64; 2]; 2] = [[40.0, 170.0], [120.0, 170.0]];

/// Direct Selection on a targeted saved path of a square and a line.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": SQUARE}, {"closed": false, "knots": LINE}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::DirectSelection;
    app.ui.selected_path = Some("Path 1".into());
    app
}

/// Every anchor of the path, moved back by `d` for the square's.
fn anchors(app: &PhotocraftApp, d: [f64; 2]) -> Vec<[f64; 2]> {
    let path = &app.session.active().unwrap().doc.paths[0].path;
    let back = |s: usize, v: f64, d: f64| (if s == 0 { v - d } else { v }).round();
    path.subpaths.iter().enumerate().flat_map(|(s, sp)| sp.knots.iter().map(move |k| [back(s, k.anchor.x, d[0]), back(s, k.anchor.y, d[1])])).collect()
}

fn start() -> Vec<[f64; 2]> {
    SQUARE.into_iter().chain(LINE).collect()
}

#[test]
fn a_ctrl_drag_on_an_anchor_or_segment_moves_its_whole_subpath_in_one_step() {
    for from in [[120.0, 40.0], [40.0, 80.0]] {
        let mut app = app();
        let to = [from[0] + 20.0, from[1] + 10.0];
        assert_eq!(added(&mut app, |a| drag(a, from, to, Modifiers::COMMAND)), ["Drag Paths"], "{from:?}");
        assert_eq!(anchors(&app, [20.0, 10.0]), start(), "{from:?}: the square moved, the line stayed");
        assert_eq!(app.ui.direct_selection.anchors, [[0, 0], [0, 1], [0, 2], [0, 3]], "{from:?}: its anchors stay selected");
        assert!(super::still_valid(&app, &app.ui.direct_selection), "{from:?}: for the next edit");
    }
}

/// ⌘/Ctrl pressed with no button down, the pointer resting on the clicked anchor, leaves Direct Selection's own keys:
/// ⌘A selects every anchor of the path (not the canvas) and ⌘ arrows move the selected anchor.
#[test]
fn ctrl_held_over_the_clicked_anchor_keeps_select_all_and_nudge() {
    let at = [120.0, 40.0];
    let mut app = app();
    testing::click(&mut app, at, Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors, [[0, 1]]);
    testing::modifiers(&mut app, Modifiers::COMMAND);
    testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.anchors, [[0, 0], [0, 1], [0, 2], [0, 3], [1, 0], [1, 1]], "every anchor of the path");
    assert!(app.session.active().unwrap().doc.selection.is_none(), "no pixel selection was made");

    let mut app = self::app();
    testing::click(&mut app, at, Modifiers::NONE);
    testing::modifiers(&mut app, Modifiers::COMMAND);
    let before = anchors(&app, [0.0; 2]);
    testing::key(&mut app, egui::Key::ArrowRight, Modifiers::COMMAND);
    let after = anchors(&app, [0.0; 2]);
    assert!(after[1][0] > before[1][0], "the selected anchor moved right: {before:?} -> {after:?}");
    for i in [0, 2, 3, 4, 5] {
        assert_eq!(after[i], before[i], "anchor {i} stayed");
    }
}

/// Off every component ⌘ was not measured: it stays Direct Selection's marquee.
#[test]
fn a_ctrl_drag_from_empty_canvas_still_selects_anchors() {
    let mut app = app();
    assert!(added(&mut app, |a| drag(a, [20.0, 20.0], [60.0, 60.0], Modifiers::COMMAND)).is_empty());
    assert_eq!(app.ui.direct_selection.anchors, [[0, 0]]);
    assert_eq!(anchors(&app, [0.0; 2]), start());
}

/// Once the lend is over (⌘/Ctrl let go, or the pointer moved off the path with it held) the keys are the overlay's
/// again: the clicked anchor has the focus back.
#[test]
fn the_clicked_anchor_has_its_keys_again_after_the_lend() {
    for (mods, to) in [(Modifiers::NONE, [120.0, 40.0]), (Modifiers::COMMAND, [180.0, 20.0])] {
        let mut app = app();
        testing::click(&mut app, [120.0, 40.0], Modifiers::NONE);
        testing::modifiers(&mut app, Modifiers::COMMAND);
        testing::move_to(&mut app, to, mods);
        testing::modifiers(&mut app, mods);
        testing::key(&mut app, egui::Key::ArrowRight, mods);
        let after = anchors(&app, [0.0; 2]);
        assert!(after[1][0] > start()[1][0], "{mods:?}: the clicked anchor moved: {after:?}");
        assert_eq!(after[0], start()[0], "{mods:?}: it alone");
        testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.anchors.len(), 6, "{mods:?}: every anchor of the path");
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{mods:?}: no pixel selection was made");
    }
}

/// The anchors a Ctrl+drag leaves selected take Direct Selection's keys, though nothing was clicked before it.
#[test]
fn the_anchors_left_by_a_ctrl_drag_take_the_arrows() {
    let mut app = app();
    // A smooth first anchor: the arrows must move the anchors, not one of its handles.
    let smooth = json!({"anchor": [40, 40], "in": [20, 40], "out": [60, 40], "smooth": true});
    let square = json!({"closed": true, "knots": [smooth, [120, 40], [120, 120], [40, 120]]});
    let path = json!({"subpaths": [square, {"closed": false, "knots": LINE}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    drag(&mut app, [120.0, 80.0], [140.0, 90.0], Modifiers::COMMAND);
    testing::modifiers(&mut app, Modifiers::NONE);
    let before = anchors(&app, [0.0; 2]);
    testing::key(&mut app, egui::Key::ArrowRight, Modifiers::NONE);
    let after = anchors(&app, [0.0; 2]);
    for i in 0..4 {
        assert!(after[i][0] > before[i][0], "anchor {i} of the square moved: {before:?} -> {after:?}");
    }
    assert_eq!(after[4..], before[4..], "the line stayed");
}

/// One document in two panes: ⌘/Ctrl held over a component in either one keeps ⌘A Direct Selection's, though the other
/// pane, with no pointer on it, shows before or after.
#[test]
fn ctrl_held_in_either_of_two_panes_keeps_select_all() {
    for pane in [0, 1] {
        let mut app = app();
        testing::shown(&mut app);
        let ctx = testing::ctx(&app);
        for id in ["window.arrange.newWindowForDocument", "window.arrange.twoUpVertical"] {
            crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        }
        testing::shown(&mut app);
        let views = crate::canvas::tabs::docked_view_keys(&app);
        assert_eq!(views.len(), 2, "{views:?}");
        crate::canvas::document_windows::activate_view(&mut app, views[pane].1);
        testing::click(&mut app, [120.0, 40.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.anchors, [[0, 1]], "pane {pane}");
        testing::modifiers(&mut app, Modifiers::COMMAND);
        testing::key(&mut app, egui::Key::A, Modifiers::COMMAND);
        assert!(app.session.active().unwrap().doc.selection.is_none(), "pane {pane}: no pixel selection was made");
        assert_eq!(app.ui.direct_selection.anchors.len(), 6, "pane {pane}: every anchor of the path");
        let before = anchors(&app, [0.0; 2]);
        testing::key(&mut app, egui::Key::ArrowRight, Modifiers::COMMAND);
        let after = anchors(&app, [0.0; 2]);
        assert!(after.iter().zip(&before).all(|(after, before)| after[0] > before[0]), "pane {pane}: the anchors moved: {before:?} -> {after:?}");
    }
}

/// A focused direction handle keeps ⌘ arrows with the overlay while the pointer rests on the clicked anchor: the
/// handle moves, not the anchor.
#[test]
fn ctrl_held_over_the_clicked_anchor_leaves_the_arrows_to_a_focused_handle() {
    let mut app = app();
    let smooth = json!({"anchor": [120, 40], "in": [100, 40], "out": [140, 40], "smooth": true});
    let square = json!({"closed": true, "knots": [[40, 40], smooth, [120, 120], [40, 120]]});
    let path = json!({"subpaths": [square, {"closed": false, "knots": LINE}]});
    app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    testing::click(&mut app, [120.0, 40.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors, [[0, 1]]);
    testing::key(&mut app, egui::Key::PageDown, Modifiers::NONE);
    testing::modifiers(&mut app, Modifiers::COMMAND);
    let knot = |app: &PhotocraftApp| app.session.active().unwrap().doc.paths[0].path.subpaths[0].knots[1];
    let before = knot(&app);
    testing::key(&mut app, egui::Key::ArrowRight, Modifiers::COMMAND);
    let after = knot(&app);
    assert_eq!(after.anchor, before.anchor, "the anchor stayed");
    let moved = (after.in_ctrl.x - before.in_ctrl.x).abs() + (after.out_ctrl.x - before.out_ctrl.x).abs();
    assert!(moved > 0.0 && (after.in_ctrl != before.in_ctrl) != (after.out_ctrl != before.out_ctrl), "one handle moved alone: {before:?} -> {after:?}");
}
