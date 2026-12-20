//! #25618: a Color Lookup layer's Data Order and Table Order pairs sit in group boxes captioned with their names, and a
//! new layer's 3DLUT dropdown reads Load 3D LUT..., with no separate None entry.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    session.execute("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap();
    let app = PhotocraftApp::new(session, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1200.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

fn frames(h: &mut Harness<'_, Box<PhotocraftApp>>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
    }
}

/// A 2³ `.cube` whose output is the input.
fn identity2() -> String {
    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{r} {g} {b}\n"));
            }
        }
    }
    cube
}

/// Each order pair is captioned: the caption is drawn as text above its two radios, and each radio names its group.
#[test]
fn a_3d_cube_captions_its_order_pairs() {
    let mut h = harness();
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.setAdjustment", json!({"layer": layer, "data": identity2(), "fileName": "flat.cube"})).unwrap();
    frames(&mut h, 3);
    let rgb: Vec<_> =
        h.query_all_by_role(egui::accesskit::Role::RadioButton).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("RGB"))).collect();
    assert_eq!(rgb.len(), 2, "one RGB radio per pair");
    for (radio, group) in rgb.iter().zip(["Data Order", "Table Order"]) {
        let node = radio.accesskit_node();
        let named = node.label().unwrap_or_default().contains(group) || node.description().is_some_and(|d| d.contains(group));
        assert!(named, "{group}: {:?} / {:?}", node.label(), node.description());
        let caption = h.query_all_by_label(group).find(|n| n.accesskit_node().role() == egui::accesskit::Role::Heading).map(|n| n.rect());
        let caption = caption.expect("a caption heading");
        assert!(caption.bottom() <= radio.rect().top() + 1.0, "{group}'s caption sits above its radios");
    }
}

/// A new layer, and one after Reset, reads Load 3D LUT... and lists no None row.
#[test]
fn a_new_layer_reads_load_3d_lut() {
    let mut h = harness();
    let face = |h: &Harness<'_, Box<PhotocraftApp>>| {
        h.query_all_by_role(egui::accesskit::Role::ComboBox).next().map(|n| n.accesskit_node().value().unwrap_or_default().to_owned())
    };
    assert!(face(&h).is_some_and(|v| v.starts_with("Load 3D LUT")), "{:?}", face(&h));
    assert_popup_has_no_none(&mut h, "new layer");
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.setAdjustment", json!({"layer": layer, "lut": "warm"})).unwrap();
    frames(&mut h, 2);
    h.get_by_label("Reset to defaults").click();
    frames(&mut h, 4);
    assert!(face(&h).is_some_and(|v| v.starts_with("Load 3D LUT")), "after Reset: {:?}", face(&h));
    assert_popup_has_no_none(&mut h, "after Reset");
}

/// Opens the 3DLUT dropdown and checks that its list has the Load 3D LUT... entry and no None entry, then closes it.
fn assert_popup_has_no_none(h: &mut Harness<'_, Box<PhotocraftApp>>, when: &str) {
    h.query_all_by_role(egui::accesskit::Role::ComboBox).next().expect("the 3DLUT dropdown").click();
    frames(h, 4);
    let entries = |h: &Harness<'_, Box<PhotocraftApp>>, text: &str| {
        h.query_all_by_role(egui::accesskit::Role::ListBoxOption).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(text))).count()
    };
    assert!(entries(h, "Load 3D LUT") >= 1, "{when}: the list has a Load 3D LUT... entry");
    assert_eq!(entries(h, "None"), 0, "{when}: the list has no None entry");
    h.key_press(egui::Key::Escape);
    frames(h, 3);
}
