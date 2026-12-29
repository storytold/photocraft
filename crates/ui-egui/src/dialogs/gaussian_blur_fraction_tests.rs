//! #21811: Gaussian Blur takes a fractional Radius (the command takes 0.1 to 1000), not only whole pixels.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

fn dialog() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    super::filter_dialog::open(&mut app, "filter.blur.gaussianBlur").unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run();
    h
}

fn radius(h: &Harness<'_, Box<PhotocraftApp>>) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().numeric_value().expect("the Radius field has a number")
}

fn type_radius(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Radius").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

#[test]
fn a_typed_fractional_radius_is_kept() {
    let mut h = dialog();
    type_radius(&mut h, "7.6");
    let kept = radius(&h);
    assert!(kept > 7.0 && kept < 8.0 && kept.fract() != 0.0, "7.6 typed, field holds {kept}");
}
