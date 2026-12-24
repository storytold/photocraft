//! The Sampling Area Overlay swatch opens the workspace's plain-titled color picker.

use super::{open, take};
use crate::PhotocraftApp;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn sampling_overlay_swatch_opens_the_plain_color_picker() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#2e8b57"})).unwrap();
    app.session.execute("select.rect", json!({"x": 68, "y": 48, "width": 24, "height": 24})).unwrap();
    app.sync_views();
    open(&mut app).unwrap();
    let app_ctx = app.ctx().clone();
    let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_context(app_ctx).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    harness.run_steps(4);
    harness.get_by_role_and_label(Role::Heading, "Sampling Area Overlay").click();
    harness.run_steps(4);
    harness.get_by_label("Color").click();
    harness.run_steps(4);
    assert!(crate::color_picker_ui::top(harness.state()).is_some(), "the workspace opened its picker");
    assert!(harness.query_by_role_and_label(Role::Dialog, "Color Picker").is_some(), "the picker uses its plain title");
}
