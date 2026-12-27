//! Ctrl+/ (Cmd+/ on the Mac) toggles the layer's Lock All without the dialog Layer > Lock Layers... opens (#30760).
//! Plain / still toggles Lock Transparent Pixels (#11397).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

/// The key press and release through the window host, with the app's own frames routing it.
fn press(app: &mut PhotocraftApp, key: Key, modifiers: Modifiers) {
    crate::canvas::testing::key(app, key, modifiers);
}

fn locks(app: &PhotocraftApp) -> photocraft_doc::Locks {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().locks
}

#[test]
fn command_slash_locks_without_the_dialog_the_menu_item_opens() {
    let mut via_key = app();
    press(&mut via_key, Key::Slash, Modifiers::COMMAND);
    assert!(!via_key.dialog_open(), "Ctrl+/ opens no dialog");
    assert!(locks(&via_key).all, "Ctrl+/ locks the layer");
    let mut via_menu = app();
    crate::menus::invoke(&mut via_menu, &egui::Context::default(), "layer.lockLayers", json!({})).unwrap();
    assert!(via_menu.dialog_open(), "Lock Layers… opens the dialog");
    assert!(!locks(&via_menu).all);
}

#[test]
fn command_slash_does_nothing_when_the_menu_item_is_greyed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!crate::menus::is_enabled(&app, "layer.lockLayers"));
    press(&mut app, Key::Slash, Modifiers::COMMAND);
    assert!(app.session.active().is_none());
    assert!(!app.dialog_open());
}

#[test]
fn plain_slash_toggles_lock_transparency_and_command_slash_does_not() {
    let mut app = app();
    press(&mut app, Key::Slash, Modifiers::NONE);
    assert!(locks(&app).transparency && !locks(&app).all);
    press(&mut app, Key::Slash, Modifiers::NONE);
    assert!(!locks(&app).transparency);
    press(&mut app, Key::Slash, Modifiers::COMMAND);
    assert!(locks(&app).all);
    assert!(!locks(&app).transparency, "Ctrl+/ leaves Lock Transparent Pixels alone");
}
