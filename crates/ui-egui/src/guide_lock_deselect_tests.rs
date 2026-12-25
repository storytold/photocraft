//! View › Guides › Lock Guides deselects the selected guide, so unlocking doesn't select it again (#29716).

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::canvas_tool_menu::{self, MenuKind};
use crate::guide_select::selected;
use crate::state::Tool;

const LOCK: &str = "view.lockGuides";

/// A 200 × 100 document with a vertical guide at 100, selected by a click with the Move tool.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    click_guide(&mut app);
    app
}

fn click_guide(app: &mut PhotocraftApp) {
    testing::click(app, [100.0, 70.0], Modifiers::NONE);
    assert_eq!(selected(app), Some((true, 0)), "a click selects the guide");
}

fn toggle_lock(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, LOCK, json!({})).unwrap();
}

/// No guide is selected, and both rows that need one are greyed.
fn assert_none_selected(app: &PhotocraftApp) {
    assert_eq!(selected(app), None);
    for id in ["view.editSelectedGuides", "view.clearSelectedGuides"] {
        let row = crate::menus::menu_rows(app).into_iter().find(|row| row.command.id == id).unwrap();
        assert!(!row.enabled, "{id}");
    }
}

#[test]
fn locking_deselects_the_guide_and_changes_nothing_else() {
    let mut app = app();
    let before = app.session.active().unwrap();
    let (guides, steps) = (before.doc.guides.clone(), before.history.past_len());
    toggle_lock(&mut app);
    assert!(app.ui.extras.lock_guides);
    assert_none_selected(&app);
    toggle_lock(&mut app);
    assert!(!app.ui.extras.lock_guides);
    assert_none_selected(&app);
    let after = app.session.active().unwrap();
    assert_eq!(after.doc.guides, guides);
    assert_eq!(after.history.past_len(), steps, "no history step");
    click_guide(&mut app);
}

#[test]
fn locking_from_the_guides_right_click_menu_deselects_it_too() {
    let mut app = app();
    testing::secondary_click(&mut app, [100.0, 70.0], Modifiers::NONE);
    assert_eq!(app.ui.canvas_tool_menu.as_ref().map(|menu| &menu.kind), Some(&MenuKind::Guide));
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, LOCK);
    assert!(app.ui.extras.lock_guides);
    toggle_lock(&mut app);
    assert_none_selected(&app);
}

#[test]
fn locking_in_another_document_keeps_the_guide_selected_in_the_first() {
    let mut app = app();
    let first = app.session.active_index().unwrap();
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    assert_ne!(app.session.active_index(), Some(first));
    toggle_lock(&mut app);
    toggle_lock(&mut app);
    app.session.set_active(first);
    assert_eq!(selected(&app), Some((true, 0)));
}
