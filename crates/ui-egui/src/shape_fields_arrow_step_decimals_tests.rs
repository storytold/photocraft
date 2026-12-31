//! #19754: Up and Down in the Line tool's W and H fields step from the value as it is, keeping its
//! decimals (12.37 px Up gives 13.37, not 13), and a step past the end of the range stops at that end.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, LiveShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Line tool's options bar over an 800 x 600 document with a live horizontal line from 50,300
/// that is `length` px long and `weight` px thick.
fn bar(length: f64, weight: f64) -> (H, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [50.0 + length, 300], "weight": weight})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Line;
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    (h, id)
}

/// Clicks into the field labelled `label`.
fn focus(h: &mut H, label: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
}

/// Types `text` into the field labelled `label`, then commits it with Enter (#19757).
fn type_into(h: &mut H, label: &str, text: &str) {
    focus(h, label);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// Presses `key` with `modifiers` in the field labelled `label`, then Enter: the line changes when the field
/// commits (#19757).
fn step(h: &mut H, label: &str, modifiers: egui::Modifiers, key: egui::Key) {
    focus(h, label);
    h.key_press_modifiers(modifiers, key);
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The line's length and weight.
fn line(h: &H, id: LayerId) -> (f64, f64) {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => match &sh.live {
            Some(LiveShape::Line { from, to, weight }) => ((to[0] - from[0]).hypot(to[1] - from[1]), *weight),
            Some(LiveShape::ArrowLine { from, to, weight, .. }) => ((to[0] - from[0]).hypot(to[1] - from[1]), *weight),
            other => panic!("a live line, got {other:?}"),
        },
        _ => panic!("a shape layer"),
    }
}

/// The side the field labelled `label` edits: W the length, H the thickness.
fn side(h: &H, id: LayerId, label: &str) -> f64 {
    let (length, weight) = line(h, id);
    if label == "W:" { length } else { weight }
}

fn fraction(v: f64) -> f64 {
    v - v.floor()
}

#[test]
fn up_and_down_keep_the_values_decimals() {
    for label in ["W:", "H:"] {
        for (key, sign) in [(egui::Key::ArrowUp, 1.0), (egui::Key::ArrowDown, -1.0)] {
            let (mut h, id) = bar(120.37, 4.37);
            let before = side(&h, id, label);
            step(&mut h, label, egui::Modifiers::NONE, key);
            let after = side(&h, id, label);
            assert!((after - before) * sign > 0.0, "{label} {key:?} moves the value: {before} to {after}");
            assert!((fraction(after) - fraction(before)).abs() < 1e-3, "{label} {key:?} keeps the decimals: {before} to {after}");
        }
    }
}

#[test]
fn a_step_past_the_end_of_the_range_stops_at_the_end() {
    for (label, typed, key) in [("W:", "299999.5", egui::Key::ArrowUp), ("H:", "1.5", egui::Key::ArrowDown)] {
        let (mut h, id) = bar(120.37, 4.37);
        type_into(&mut h, label, typed);
        let before = side(&h, id, label);
        step(&mut h, label, egui::Modifiers::SHIFT, key);
        let after = side(&h, id, label);
        let end = if key == egui::Key::ArrowUp { 300_000.0 } else { 1.0 };
        assert!((after - end).abs() < 1e-6, "{label} {typed} Shift+{key:?} stops at the end {end}: {before} to {after}");
    }
}
