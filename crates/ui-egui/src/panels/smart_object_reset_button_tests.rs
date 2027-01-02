//! #31366: the Transform section's title row of a smart object has a Reset Transform button. It runs
//! `layer.smartObjects.resetTransform`, is greyed where that command is (Lock All), and other layer kinds do not get it.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

use super::*;

/// The Properties panel over a document with a painted layer turned into a smart object and scaled to 200 %, drawn in
/// the Pro theme. `kind` "pixel" leaves the layer as it is.
fn harness(kind: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    session.execute("paint.stroke", json!({"points": [[20, 20]], "size": 8})).unwrap();
    if kind == "smart" {
        session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        session.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    }
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    // The shape tool's options can offer similarly named actions; this witness addresses Properties.
    app.ui.tool = crate::state::Tool::Brush;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    h
}

/// The active smart object's scale along x (1.0 at 100 %).
fn scale_x(h: &Harness<'_, Box<PhotocraftApp>>) -> f64 {
    let s = h.state().session.active().unwrap();
    match &s.doc.layer(s.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.transform.m[0].hypot(sm.transform.m[1]),
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

#[test]
fn a_smart_object_shows_the_button_and_it_resets_the_placement_in_one_step() {
    let mut h = harness("smart");
    assert!((scale_x(&h) - 2.0).abs() < 1e-6, "the object starts at 200 %");
    let steps = h.state().session.active().unwrap().history.past_len();
    let button = h.get_by_label("Reset Transform");
    assert_eq!(button.accesskit_node().role(), egui::accesskit::Role::Button);
    button.click();
    h.run_steps(4);
    assert!((scale_x(&h) - 1.0).abs() < 1e-6, "the click returns it to 100 %");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "one history step");
}

#[test]
fn the_button_is_disabled_under_lock_all() {
    let mut h = harness("smart");
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.run_steps(4);
    let button = h.get_by_label("Reset Transform");
    assert!(button.accesskit_node().is_disabled(), "greyed with Lock All, as its command is");
    button.click();
    h.run_steps(4);
    assert!((scale_x(&h) - 2.0).abs() < 1e-6, "a click does nothing");
}

#[test]
fn a_pixel_layer_gets_no_button() {
    let h = harness("pixel");
    assert!(h.query_by_label("Reset Transform").is_none());
}

#[test]
fn the_button_is_disabled_while_a_transform_box_is_open() {
    let mut h = harness("smart");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box is open");
    let button = h.get_by_label("Reset Transform");
    assert!(button.accesskit_node().is_disabled(), "greyed under the box, as the fields are");
    button.click();
    h.run_steps(4);
    assert!((scale_x(&h) - 2.0).abs() < 1e-6, "a click does nothing");
}

#[test]
fn the_button_is_reached_and_pressed_by_keyboard() {
    let mut h = harness("smart");
    h.get_by_label("Reset Transform").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((scale_x(&h) - 1.0).abs() < 1e-6, "Enter on the focused button returns the object to 100 %");
}
