//! #29272: Make Selection keeps the last Feather Radius and Anti-aliased for its dialog and for the
//! Paths panel's load button.

use craft::behavior::geometry::SelectionOperation;
use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// A document with a rectangle as the Work Path.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let knots = json!([[100, 100], [300, 100], [300, 200], [100, 200]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

/// Opens Make Selection…, presses OK and returns the params it ran with.
fn confirm_dialog(mut app: Box<PhotocraftApp>) -> Value {
    choose_open(&mut app, "path.toSelection");
    assert!(dialog_open(&app));
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h.get_by_label("OK").click();
    h.run_steps(3);
    h.state().session.journal.last().unwrap().1.clone()
}

fn bounds(app: &PhotocraftApp) -> [i32; 4] {
    let r = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    [r.x0, r.y0, r.x1, r.y1]
}

fn load_button(app: &mut PhotocraftApp) {
    let event = PathsEvent::footer(PathsFooterButton::Load, vec![PathRef::Work], Mods::NONE);
    crate::vector_ui::apply_paths_event(app, event);
}

#[test]
fn the_dialog_opens_with_the_values_last_used() {
    let mut app = app();
    app.run("path.toSelection", json!({"feather": 6, "antiAlias": false})).unwrap();
    // Neither the shortcut nor the combining commands change them.
    crate::vector_ui::path_to_selection(&mut app, json!({})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[50, 50], [90, 50], [90, 90]]}]}})).unwrap();
    app.run("path.addToSelection", json!({})).unwrap();
    let params = confirm_dialog(app);
    assert_eq!(params.get("feather").and_then(Value::as_f64), Some(6.0));
    assert_eq!(params.get("antiAlias"), Some(&json!(false)));
    assert_eq!(params.get("mode"), Some(&json!("replace")));
}

#[test]
fn the_load_button_and_a_script_without_a_feather_use_the_last_one() {
    let mut app = app();
    load_button(&mut app);
    let hard = bounds(&app);
    app.run("path.toSelection", json!({"feather": 6})).unwrap();
    let soft = bounds(&app);
    assert_ne!(hard, soft);
    for button in [true, false] {
        app.run("select.deselect", json!({})).unwrap();
        if button {
            load_button(&mut app);
        } else {
            app.run("path.toSelection", json!({})).unwrap();
        }
        assert_eq!(bounds(&app), soft, "button: {button}");
    }
    // A refused call keeps nothing, and an explicit 0 is used and kept.
    assert!(app.run("path.toSelection", json!({"feather": "4"})).is_err());
    assert_eq!(photocraft_engine::vector_cmds::make_selection_values(&app.session), (6.0, true));
    app.run("path.toSelection", json!({"feather": 0})).unwrap();
    assert_eq!(bounds(&app), hard);
    // A feather out of range is kept as the one used.
    app.run("path.toSelection", json!({"feather": 300})).unwrap();
    assert_eq!(photocraft_engine::vector_cmds::make_selection_values(&app.session), (250.0, true));
}

#[test]
fn the_load_button_uses_the_last_anti_alias_too() {
    let mut app = app();
    app.run("path.toSelection", json!({"feather": 6, "antiAlias": false})).unwrap();
    // Deselected, so that the load's own step is the only way a selection and a journal entry appear.
    app.run("select.deselect", json!({})).unwrap();
    let steps = app.session.journal.len();
    load_button(&mut app);
    assert_eq!(app.session.journal.len(), steps + 1, "the load ran one command");
    assert!(app.session.active().unwrap().doc.selection.is_some(), "the load made the selection");
    let (id, params) = app.session.journal.last().unwrap().clone();
    assert_eq!(id, "path.toSelection");
    assert_eq!(params.get("feather").and_then(Value::as_f64), Some(6.0));
    assert_eq!(params.get("antiAlias"), Some(&json!(false)));
}

#[test]
fn the_other_loads_neither_use_nor_change_the_last_values() {
    let mut app = app();
    load_button(&mut app);
    let hard = bounds(&app);
    app.run("path.toSelection", json!({"feather": 6, "antiAlias": false})).unwrap();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::load_selection(PathRef::Work, SelectionOperation::New));
    assert_eq!(bounds(&app), hard, "the thumbnail");
    app.run("select.deselect", json!({})).unwrap();
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::footer_drop(PathsFooterButton::Load, vec![PathRef::Work]));
    assert_eq!(bounds(&app), hard, "the dropped row");
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "path.addToSelection", json!({"feather": 3})).unwrap();
    assert_eq!(photocraft_engine::vector_cmds::make_selection_values(&app.session), (6.0, false));
}
