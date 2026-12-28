//! #12728: with Add Anchor Point, Esc first clears anchors selected on the saved path targeted in
//! the Paths panel, then deselects that path, so its outline goes and a click on a segment adds
//! nothing. Esc never adds a History step.

use craft::ui::shell::ScreenMode;
use egui::{Key, Modifiers};
use serde_json::json;

use super::add_anchor_delete_key_tests::{app, ctrl_click, path1, press, steps};
use super::tests::click;
use crate::canvas::testing;
use crate::direct_select::{PathRef, active_paths, candidates, editing};

/// Esc as a frame delivers it: the overlay's session keys first, then the app's Escape order.
fn escape(app: &mut crate::PhotocraftApp) {
    press(app, Key::Escape);
}

#[test]
fn the_first_escape_clears_the_selected_anchor_and_keeps_path_1() {
    let mut app = app();
    // ⌘ is Direct Selection while held: it selects the anchor at (300, 300).
    ctrl_click(&mut app, [300.0, 300.0]);
    assert_eq!((app.ui.direct_selection.target, app.ui.direct_selection.anchors.clone()), (Some(PathRef::Saved(0)), vec![[0, 1]]));
    let n = steps(&app);
    escape(&mut app);
    assert!(app.ui.direct_selection.anchors.is_empty(), "the first Esc clears the anchor");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "Path 1 stays selected in the Paths panel");
    assert!(!active_paths(&app).is_empty(), "its outline stays");
    assert_eq!(steps(&app), n, "Esc adds no History step");
}

#[test]
fn the_second_escape_deselects_path_1_and_a_click_on_a_segment_then_adds_nothing() {
    let mut app = app();
    ctrl_click(&mut app, [300.0, 300.0]);
    let n = steps(&app);
    escape(&mut app);
    escape(&mut app);
    assert_eq!(app.ui.selected_path, None, "the second Esc deselects Path 1 in the Paths panel");
    assert!(candidates(&app).is_empty(), "its outline is hidden");
    assert_eq!(steps(&app), n, "Esc adds no History step");
    let before = path1(&app);
    // The square's top edge runs from (100, 300) to (300, 300).
    click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert_eq!(path1(&app), before, "the click adds no anchor");
    assert_eq!(steps(&app), n, "and no History step");
}

#[test]
fn an_anchor_just_added_is_cleared_first_then_the_path_is_deselected() {
    let mut app = app();
    let n = steps(&app);
    click(&mut app, [200.0, 300.0], Modifiers::NONE);
    assert_eq!(path1(&app).subpaths[0].knots.len(), 5, "the click on the top edge adds an anchor");
    assert_eq!(steps(&app), n + 1);
    escape(&mut app);
    assert!(app.ui.direct_selection.anchors.is_empty());
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "the first Esc keeps Path 1 targeted");
    escape(&mut app);
    assert_eq!(app.ui.selected_path, None, "the second Esc deselects it");
    assert_eq!(steps(&app), n + 1, "neither Esc adds a History step");
}

#[test]
fn an_escape_during_a_direct_selection_drag_keeps_the_anchors_and_the_path() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    ctrl_click(&mut app, [300.0, 300.0]);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]]);
    // A marquee held with ⌘ over empty canvas.
    testing::press(&mut app, [600.0, 100.0], Modifiers::COMMAND);
    testing::move_to(&mut app, [700.0, 200.0], Modifiers::COMMAND);
    assert!(editing(&app), "the marquee is held");
    escape(&mut app);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "the anchors stay selected");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "Esc does not deselect the pixels");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "nor deactivates the path");
}

#[test]
fn escape_still_leaves_full_screen_and_deselects_pixels_first() {
    let mut app = app();
    app.ui.view.screen_mode = ScreenMode::FullScreen;
    escape(&mut app);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "leaving full screen keeps Path 1 selected");
    app.run("select.all", json!({})).unwrap();
    escape(&mut app);
    assert!(app.session.active().unwrap().doc.selection.is_none(), "Esc deselects the pixels");
    assert_eq!(app.ui.selected_path.as_deref(), Some("Path 1"), "and keeps Path 1 selected");
}

#[test]
fn with_no_path_targeted_escape_still_leaves_full_screen_and_deselects_pixels() {
    let mut app = app();
    app.ui.selected_path = None;
    app.ui.view.screen_mode = ScreenMode::FullScreen;
    escape(&mut app);
    assert_eq!(app.ui.view.screen_mode, ScreenMode::Standard);
    app.run("select.all", json!({})).unwrap();
    escape(&mut app);
    assert!(app.session.active().unwrap().doc.selection.is_none());
}

/// #33102: a shape layer's own path goes the same way, with nothing selected in the Paths panel.
#[test]
fn escape_puts_the_shape_layers_path_away_and_a_click_on_its_edge_then_adds_nothing() {
    let mut app = app();
    app.ui.selected_path = None;
    let square = json!({"subpaths": [{"closed": true, "knots": [[450, 100], [650, 100], [650, 250], [450, 250]]}]});
    let id = app.run("path.toShape", json!({"path": square, "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let shown = |app: &crate::PhotocraftApp| crate::vector_ui::overlay::overlay_paths(app, doc).iter().any(|(r, ..)| *r == PathRef::Layer(id));
    let (n, canvas) = (steps(&app), crate::panels::region_versions::canvas(&app));
    escape(&mut app);
    assert!(!shown(&app), "with no anchor picked the first Esc hides the outline");
    assert_ne!(crate::panels::region_versions::canvas(&app), canvas, "and the canvas is drawn again");
    click(&mut app, [550.0, 100.0], Modifiers::NONE);
    assert_eq!(steps(&app), n, "a click on the edge adds no anchor and no History step");
    let background = app.session.active().unwrap().doc.layers[0].id.0;
    for layer in [background, id] {
        app.run("layer.select", json!({"layer": layer})).unwrap();
        app.sync_views();
    }
    assert!(shown(&app), "choosing another layer and this one again brings the path back");

    let n = steps(&app);
    click(&mut app, [600.0, 100.0], Modifiers::NONE);
    assert_eq!((steps(&app), app.ui.direct_selection.anchors.len()), (n + 1, 1), "the click adds an anchor and selects it");

    escape(&mut app);
    assert!(app.ui.direct_selection.anchors.is_empty() && shown(&app), "the first Esc only deselects the anchor");
    escape(&mut app);
    assert!(!shown(&app), "the next one hides the outline");
    click(&mut app, [550.0, 100.0], Modifiers::NONE);
    // ⌘ is Direct Selection while held; on empty canvas it picks nothing.
    ctrl_click(&mut app, [700.0, 500.0]);
    click(&mut app, [550.0, 100.0], Modifiers::NONE);
    assert_eq!(steps(&app), n + 1, "a click on the edge adds no anchor and no History step");

    ctrl_click(&mut app, [650.0, 250.0]);
    assert!(shown(&app), "picking one of its anchors brings the path back");
    escape(&mut app);
    escape(&mut app);
    assert!(!shown(&app));
    app.ui.tool = crate::state::Tool::DirectSelection;
    app.sync_views();
    app.ui.tool = crate::state::Tool::AddAnchorPoint;
    assert!(shown(&app), "so does choosing another tool");
    escape(&mut app);
    assert!(!shown(&app), "Esc hides the path again");
    crate::tool_memory::select(&mut app, crate::state::Tool::DirectSelection);
    crate::tool_memory::select(&mut app, crate::state::Tool::AddAnchorPoint);
    assert!(shown(&app), "also when both choices land before the next frame");
}
