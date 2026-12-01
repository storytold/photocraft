//! #18438: Delete / Backspace with a selection on the Background opens Fill, not Clear.

use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::delete_key_command;

fn app_with_background_selection() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let bg = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app
}

#[test]
fn delete_on_background_with_a_selection_opens_fill() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);
}

#[test]
fn delete_on_a_normal_layer_keeps_clear() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

#[test]
fn edit_clear_id_passthrough_unchanged_for_other_commands() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "layer.delete".into()), "layer.delete");
}

#[test]
fn fill_opens_on_content_aware_for_background_selection() {
    let app = app_with_background_selection();
    assert_eq!(crate::fill_ui::opening_contents_for_test(&app), "contentAware");
}
