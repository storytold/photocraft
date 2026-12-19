//! The Combine Shapes section needs a shape among the selected layers: two pixel layers do not show it.
use super::*;
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};

fn harness(mut app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    app.ui.tool = crate::state::Tool::Brush;
    let builder = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 900.0));
    let mut h = builder.with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 64})).unwrap();
    app
}

fn two_pixel_layers() -> Box<PhotocraftApp> {
    let mut app = new_app();
    let a = app.run("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app
}

fn two_shape_layers() -> Box<PhotocraftApp> {
    let mut app = new_app();
    let a = app.run("shape.create", json!({"kind": "rect", "rect": [8, 8, 40, 32], "fill": "#cc4422"})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [28, 20, 40, 32], "fill": "#2266cc"})).unwrap();
    app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app
}

#[test]
fn two_pixel_layers_show_no_combine_shapes() {
    let app = two_pixel_layers();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    let h = harness(app);
    assert!(h.query_by_label("Combine Shapes").is_none());
    assert!(h.query_by_label("Unite Shapes").is_none());
}

#[test]
fn two_shape_layers_still_show_combine_shapes() {
    let app = two_shape_layers();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    let h = harness(app);
    assert!(h.query_by_label("Unite Shapes").is_some());
}

#[test]
fn translated_command_buttons_in_combine_shapes() {
    let Some(lang) = crate::i18n::Lang::from_code("tr") else { return };
    let mut app = two_shape_layers();
    app.session.edit_prefs(|prefs| prefs.interface.language = "tr".into());
    let h = harness(app);
    for label in ["Unite Shapes", "Subtract Front Shape", "Unite Shapes at Overlap", "Subtract Shapes at Overlap", "Merge Shape Components"] {
        let translated = crate::i18n::tr(lang, label);
        assert_ne!(translated, label);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, translated).is_some(), "no translated {translated} button");
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, label).is_none());
    }
}
