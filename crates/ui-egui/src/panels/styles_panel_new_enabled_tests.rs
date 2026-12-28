//! New in the Styles footer follows the active layer's effects (#32117).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn new_follows_adding_and_removing_the_last_effect() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(480.0, 500.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                super::styles_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::Button, "New").accesskit_node().is_disabled());
    h.state_mut().run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    h.run_steps(4);
    assert!(!h.get_by_role_and_label(Role::Button, "New").accesskit_node().is_disabled());
    h.state_mut().run("layer.layerStyle.clear", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::Button, "New").accesskit_node().is_disabled());
}

#[test]
fn styles_version_follows_whether_the_active_layer_has_a_style() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
    let version = |app: &PhotocraftApp| crate::panels::region_versions::panel(app, "styles");
    let bare = version(&app);
    app.run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    let styled = version(&app);
    assert_ne!(styled, bare, "the Styles body runs again once New can save the layer");
    app.run("layer.layerStyle.clear", json!({})).unwrap();
    assert_eq!(version(&app), bare);
}
