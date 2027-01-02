//! #17904: one type editing session ends in one history state, its typing and its size, tracking,
//! kerning, leading and baseline keys alike, and one Undo takes the whole session back. The ⇧⌘
//! character toggles are in `edit_toggle_one_state_tests.rs` (#28582).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app
}

/// Start editing `layer` with the characters `anchor`..`caret` selected.
fn edit_type(app: &mut PhotocraftApp, layer: u64, anchor: usize, caret: usize) {
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    edit_active(app);
    let ed = app.ui.text_edit.as_mut().expect("the session starts");
    (ed.anchor, ed.caret) = (anchor, caret);
}

fn press(app: &mut PhotocraftApp, modifiers: Modifiers, key: Key) {
    testing::key(app, key, modifiers);
}

/// The characters `anchor`..`caret` selected again.
fn select(app: &mut PhotocraftApp, anchor: usize, caret: usize) {
    let ed = app.ui.text_edit.as_mut().expect("the session is open");
    (ed.anchor, ed.caret) = (anchor, caret);
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The type layer's text, character runs and paragraph runs as one value, compared whole.
fn layer(app: &PhotocraftApp, id: u64) -> String {
    match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => format!("{:?}", (t.text.clone(), t.runs.clone(), t.paragraphs.clone())),
        _ => panic!("not text"),
    }
}

/// The session's formatting keys on "Hello world": a size step, a tracking step, a kerning step at a
/// collapsed caret inside "He", a leading step and a baseline step.
fn format_keys(app: &mut PhotocraftApp) {
    select(app, 0, 2);
    press(app, Modifiers::COMMAND | Modifiers::SHIFT, Key::Period);
    press(app, Modifiers::ALT, Key::ArrowRight);
    select(app, 1, 1);
    press(app, Modifiers::ALT, Key::ArrowRight);
    select(app, 0, 2);
    press(app, Modifiers::ALT, Key::ArrowDown);
    press(app, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowUp);
}

#[test]
fn typing_and_formatting_keys_end_in_one_history_state() {
    let mut app = new_app();
    let id = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let before = layer(&app, id);
    let base = history(&app);
    edit_type(&mut app, id, 0, 5);
    format_keys(&mut app);
    select(&mut app, 0, 5);
    crate::tools::type_tool::host::type_text(&mut app, "X");
    assert_eq!(history(&app), base + 1, "one state while editing");

    super::commit(&mut app);

    assert_eq!(history(&app), base + 1, "the commit adds nothing");
    assert_ne!(layer(&app, id), before, "the session changed the layer");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(layer(&app, id), before, "one Undo takes the whole session back");
}

#[test]
fn a_session_of_only_formatting_keys_adds_one_state() {
    let mut app = new_app();
    let id = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let before = layer(&app, id);
    let base = history(&app);
    edit_type(&mut app, id, 0, 5);
    format_keys(&mut app);

    super::commit(&mut app);

    assert_ne!(layer(&app, id), before, "the keys changed the layer");
    assert_eq!(history(&app), base + 1);
}
