#![cfg(not(target_os = "macos"))]

use crate::{PhotocraftApp, filter_dialog};
use egui::{Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

#[test]
fn alt_a_targets_the_angle_number() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":64})).unwrap();
    filter_dialog::open(&mut app, "filter.distort.twirl").unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200., 900.))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::ALT, Key::A);
    h.run_steps(3);
    let angle = h.get_by_role_and_label(Role::SpinButton, "Angle");
    assert!(angle.is_focused());
    h.event(egui::Event::Text("37".into()));
    h.run_steps(2);
    let angle = h.get_by_role_and_label(Role::SpinButton, "Angle");
    assert_eq!(angle.accesskit_node().value().unwrap_or_default().trim_end_matches('°').trim(), "37");
}
