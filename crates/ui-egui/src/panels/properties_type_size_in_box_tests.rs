//! #25390: with several type layers in a changed Skew box, Properties' Character size follows the box, live, as the
//! layers would read once it is committed; cancelling the box brings back the old size.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Two 60 pt point type layers, "Hello" and "World", both selected, under Properties.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let hello = app.run("type.create", json!({"x": 100, "y": 200, "text": "Hello", "size": 60})).unwrap()["layer"].as_u64().unwrap();
    let world = app.run("type.create", json!({"x": 100, "y": 400, "text": "World", "size": 60})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": hello})).unwrap();
    app.run("layer.select", json!({"layer": world, "mode": "add"})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The Character size field's value in points.
fn size(h: &H) -> f64 {
    let node = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
        .expect("the Character size field");
    node.accesskit_node().numeric_value().expect("the size field shows a value")
}

/// Opens Edit > Transform > Skew over both layers.
fn open_skew(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.transform.as_ref().expect("the box is open").layers.len(), 2, "one box over both layers");
}

/// Slides the box's top edge `dx` to the right, as a Skew corner or edge drag on type does; returns the factor the
/// box's left edge grew by.
fn skew_top(h: &mut H, dx: f64) -> f64 {
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    t.edit_box(|b| {
        b.quad[0].x += dx;
        b.quad[1].x += dx;
    });
    let [a, _, _, d] = t.session.quad();
    let r = t.session.rect();
    let grew = (a - d).hypot() / (r.y1 - r.y0);
    h.run_steps(4);
    grew
}

#[test]
fn the_size_follows_a_skewed_box_and_returns_when_it_is_cancelled() {
    let mut h = harness();
    let before = size(&h);
    assert!((before - 60.0).abs() < 0.01, "both layers read 60 pt: {before}");
    open_skew(&mut h);
    assert!((size(&h) - before).abs() < 0.01, "an untouched box keeps the size");

    let grew = skew_top(&mut h, 40.0);
    assert!(grew > 1.0);
    let skewed = size(&h);
    assert!((skewed - before * grew).abs() < 0.01, "the size grows with the box's slanted side: {skewed} for {grew}");
    let further = {
        let grew = skew_top(&mut h, 40.0);
        (size(&h), grew)
    };
    assert!(further.0 > skewed && (further.0 - before * further.1).abs() < 0.01, "and follows it live: {further:?}");

    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none());
    assert!((size(&h) - before).abs() < 0.01, "cancelled, the old size is back: {}", size(&h));
}

#[test]
fn one_type_layers_box_keeps_todays_size() {
    let mut h = harness();
    let active = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.select", json!({"layer": active})).unwrap();
    h.run_steps(4);
    let before = size(&h);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.layers.is_empty()), "a box over the one layer");
    skew_top(&mut h, 40.0);
    assert!((size(&h) - before).abs() < 0.01, "one layer's box was not measured: {}", size(&h));
}

#[test]
fn typing_or_stepping_size_during_an_open_box_keeps_the_entered_size() {
    let mut h = harness();
    open_skew(&mut h);
    let grew = skew_top(&mut h, 40.0);
    let skewed = size(&h);
    assert!((skewed - 60.0 * grew).abs() < 0.01);

    fn field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
        h.query_all_by_role(Role::SpinButton)
            .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
            .expect("the Character size field")
    }

    // Typing a target size sets it in the box's scale so the field stays at what was typed.
    field(&h).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    field(&h).type_text("66");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!((size(&h) - 66.0).abs() < 0.02, "typing 66 should stay 66 pt in the field, got {}", size(&h));

    // Stepping from the shown size steps by 1 pt without re-multiplying by the box factor.
    field(&h).click();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(4);
    assert!((size(&h) - 67.0).abs() < 0.02, "stepping up from 66 should reach 67 pt, got {}", size(&h));
}
