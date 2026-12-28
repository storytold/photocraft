//! Layer > Lock Layers... opens the Lock Layers dialog; Ctrl+/ alone toggles Lock All without it (#30760).

use serde_json::json;

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

fn all_locked(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().locks.all
}

#[test]
fn the_menu_item_opens_the_dialog_and_locks_nothing() {
    let mut app = app();
    crate::menus::invoke(&mut app, &egui::Context::default(), "layer.lockLayers", json!({})).unwrap();
    assert!(app.dialog_open());
    assert!(!all_locked(&app));
}

#[test]
fn automation_without_values_still_toggles() {
    let mut app = app();
    app.control_invoked = true;
    crate::menus::invoke(&mut app, &egui::Context::default(), "layer.lockLayers", json!({})).unwrap();
    assert!(!app.dialog_open());
    assert!(all_locked(&app));
}

/// A menu bar pick reaches the app as a fired command, not through `menus::invoke` directly.
#[test]
fn a_menu_bar_pick_opens_the_dialog() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::canvas::testing::frame(&mut app);
    craft::ui::runtime::commands::fire(&ctx, craft::ui::runtime::commands::CommandRef::new("layer.lockLayers"), craft::ui::runtime::commands::FireSource::Menu);
    crate::canvas::testing::frame(&mut app);
    crate::canvas::testing::frame(&mut app);
    assert!(app.dialog_open());
    assert!(!all_locked(&app));
}
