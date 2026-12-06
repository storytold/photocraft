//! Free Transform's cursor follows a held modifier: over a corner, Ctrl/Cmd shows the distort
//! cursor and over an edge the skew cursor, both when the key goes down while the pointer is
//! still and when the pointer moves with the key held.

use craft::behavior::{Cursor, PaintedCursor};
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

fn transforming() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    app.run("layer.new", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 120})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    testing::shown(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    testing::shown(&mut app);
    assert!(app.ui.transform.is_some(), "Free Transform is open");
    app
}

fn cursor(app: &PhotocraftApp) -> Option<Cursor> {
    craft::ui::runtime::cursor::current(app.ctx())
}

fn distort(c: &Option<Cursor>) -> bool {
    matches!(c, Some(Cursor::Painted(PaintedCursor::Distort { .. })))
}

fn skew(c: &Option<Cursor>) -> bool {
    matches!(c, Some(Cursor::Painted(PaintedCursor::Skew { .. })))
}

#[test]
fn ctrl_over_a_corner_shows_distort_and_over_an_edge_shows_skew_with_a_still_pointer() {
    for (at, check, name) in [([100.0, 100.0], distort as fn(&Option<Cursor>) -> bool, "corner"), ([200.0, 100.0], skew, "edge")] {
        let mut app = transforming();
        testing::move_to(&mut app, at, Modifiers::NONE);
        let plain = cursor(&app);
        assert!(!check(&plain), "{name}: no modifier, no distort/skew cursor: {plain:?}");
        testing::modifiers(&mut app, Modifiers::COMMAND);
        let held = cursor(&app);
        assert!(check(&held), "{name}: Ctrl/Cmd down with a still pointer: {held:?}");
        testing::modifiers(&mut app, Modifiers::NONE);
        assert_eq!(cursor(&app), plain, "{name}: Ctrl/Cmd up brings the plain cursor back");
    }
}

#[test]
fn ctrl_held_while_moving_onto_a_corner_shows_distort() {
    let mut app = transforming();
    testing::move_to(&mut app, [150.0, 150.0], Modifiers::COMMAND);
    testing::move_to(&mut app, [100.0, 100.0], Modifiers::COMMAND);
    let c = cursor(&app);
    assert!(distort(&c), "{c:?}");
}
