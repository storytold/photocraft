//! #26497: with several type layers in a Free Transform box, Properties' Character size follows values typed into the
//! options bar as it follows a handle drag (#25390): the reference application reads two 40 pt layers at 46.19 pt
//! with an H skew of 30 degrees typed in, keeps that with a V skew added, and goes back to 40 pt when the box is
//! cancelled. A distorted box has no single map of the layers and keeps today's size.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The whole window over two 40 pt point type layers, "Alpha" and "Beta", both selected, with Properties shown and
/// Edit > Free Transform open over both.
fn free_transform_over_two_type_layers() -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1400.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
        let alpha = app.run("type.create", json!({"x": 100, "y": 100, "text": "Alpha", "size": 40})).unwrap()["layer"].as_u64().unwrap();
        let beta = app.run("type.create", json!({"x": 100, "y": 250, "text": "Beta", "size": 40})).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.select", json!({"layer": alpha})).unwrap();
        app.run("layer.select", json!({"layer": beta, "mode": "add"})).unwrap();
        app
    });
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(4);
    assert!((size(&h) - 40.0).abs() < 0.01, "both layers read 40 pt: {}", size(&h));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.transform.as_ref().expect("the box is open").layers.len(), 2, "one box over both layers");
    h
}

/// The Character size field's value in points.
fn size(h: &AppHarness) -> f64 {
    let node = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
        .expect("the Character size field");
    node.accesskit_node().numeric_value().expect("the size field shows a value")
}

/// Types `text` into the options bar's field named `name` and leaves it with Tab, as a user does.
fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    fn field<'a>(h: &'a AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
        h.get_all_by_label(name).find(|n| n.accesskit_node().role() != Role::Button).expect("the field")
    }
    field(h, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    field(h, name).type_text(text);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn a_skew_typed_into_the_options_bar_changes_the_size_and_cancel_brings_it_back() {
    let mut h = free_transform_over_two_type_layers();
    type_into(&mut h, "Horizontal skew", "30");
    assert!(!h.state().ui.transform.as_ref().unwrap().untouched(), "the typed skew changed the box");
    let skewed = size(&h);
    // The size grows with the box's slanted side: 40 / cos 30° = 46.19 pt, as the reference application reads it.
    assert!((skewed * 30f64.to_radians().cos() - 40.0).abs() < 0.02, "the size follows the typed skew: {skewed}");

    type_into(&mut h, "Vertical skew", "20");
    assert!((size(&h) - skewed).abs() < 0.02, "a V skew keeps the box's vertical side: {} after {skewed}", size(&h));

    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none());
    assert!((size(&h) - 40.0).abs() < 0.01, "cancelled, the old size is back: {}", size(&h));
}

#[test]
fn a_distorted_box_keeps_todays_size() {
    let mut h = free_transform_over_two_type_layers();
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    t.edit_box(|b| b.quad[3].x += 60.0);
    h.run_steps(4);
    assert!(!h.state().ui.transform.as_ref().unwrap().untouched());
    assert!((size(&h) - 40.0).abs() < 0.01, "a distorted box has no single map of the layers: {}", size(&h));
}
