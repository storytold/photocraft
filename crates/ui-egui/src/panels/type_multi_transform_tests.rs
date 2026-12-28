//! #31502: with two type layers selected, the Transform fields show their joined box and a typed W, H, X or Y changes
//! both layers in one history step: a size edit scales both by the same factor about the joined box's top left corner,
//! a position edit moves both by the same distance. Selections the reference application was not measured on (a hidden
//! layer, more than two layers) keep acting on the active layer alone.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 900 x 600 document at 72 ppi with a point text, a paragraph text in a 300 x 150 box and a third point text, under
/// the Move tool. Returns the harness and the three ids.
fn harness() -> (H, [u64; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 900, "height": 600, "resolution": 72})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    let mut make = |params: serde_json::Value| app.run("type.create", params).unwrap()["layer"].as_u64().unwrap();
    let ids = [
        make(json!({"x": 100, "y": 150, "text": "Hello World", "size": 48})),
        make(json!({"box": [100, 300, 300, 150], "text": "A paragraph of text in a box", "size": 18})),
        make(json!({"x": 100, "y": 500, "text": "Third", "size": 24})),
    ];
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1400.0, 900.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    (h, ids)
}

fn select(h: &mut H, ids: &[u64]) {
    h.state_mut().run("layer.select", json!({"layer": ids[0], "mode": "replace"})).unwrap();
    for id in &ids[1..] {
        h.state_mut().run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    h.run_steps(6);
}

fn field_at(h: &H, label: &str) -> Pos2 {
    let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
    node.unwrap_or_else(|| panic!("the panel's {label} field")).rect().center()
}

/// What the panel's W, H, X and Y read.
fn values(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|label| {
        let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
        node.and_then(|node| node.accesskit_node().numeric_value()).unwrap_or_else(|| panic!("the panel's {label} value"))
    })
}

fn type_into(h: &mut H, field: &str, text: &str) {
    let at = field_at(h, field);
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The frames the Transform section shows for `ids`.
fn frames(h: &mut H, ids: &[u64]) -> Vec<[f64; 4]> {
    ids.iter().map(|&id| crate::layer_props_ui::current_frame(h.state_mut(), LayerId(id)).unwrap()).collect()
}

fn width(f: [f64; 4]) -> f64 {
    f[2] - f[0]
}

#[test]
fn width_typed_on_two_type_layers_scales_both_in_one_step() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    let before = frames(&mut h, &[a, b]);
    let [w, _, x, y] = values(&h);
    assert_eq!(w, before.iter().map(|f| f[2]).fold(f64::MIN, f64::max) - before.iter().map(|f| f[0]).fold(f64::MAX, f64::min), "the union");
    let steps_before = steps(&h);
    type_into(&mut h, "Width", "400");
    let after = frames(&mut h, &[a, b]);
    let [w_now, _, x_now, y_now] = values(&h);
    assert!((w_now - 400.0).abs() <= 1.0, "the union is 400 wide, got {w_now}");
    assert_eq!((x_now, y_now), (x, y), "the top left corner stays");
    let factor = |i: usize| width(after[i]) / width(before[i]);
    assert!((factor(0) - factor(1)).abs() < 0.02, "both scale by one factor: {} and {}", factor(0), factor(1));
    assert!(factor(0) > 1.0 && factor(1) > 1.0, "both layers changed");
    assert_eq!(steps(&h), steps_before + 1, "one history step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(frames(&mut h, &[a, b]), before, "one undo restores both");
}

#[test]
fn x_and_y_typed_on_two_type_layers_move_both_by_the_same_distance_in_one_step() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    let before = frames(&mut h, &[a, b]);
    let [_, _, x, y] = values(&h);
    for (field, text, dx, dy) in [("X position", format!("{}", x + 50.0), 50.0, 0.0), ("Y position", format!("{}", y + 20.0), 0.0, 20.0)] {
        let now = frames(&mut h, &[a, b]);
        let steps_before = steps(&h);
        type_into(&mut h, field, &text);
        let moved = frames(&mut h, &[a, b]);
        for i in 0..2 {
            assert_eq!([moved[i][0] - now[i][0], moved[i][1] - now[i][1]], [dx, dy], "{field}, layer {i}");
        }
        assert_eq!(steps(&h), steps_before + 1, "{field}: one history step");
    }
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(frames(&mut h, &[a, b]), before, "two undos restore both layers");
}

#[test]
fn a_hidden_layer_in_the_selection_keeps_the_active_layer_alone() {
    let (mut h, [a, b, _]) = harness();
    h.state_mut().run("layer.hideLayers", json!({"layer": a})).unwrap();
    select(&mut h, &[a, b]);
    let hidden_before = frames(&mut h, &[a])[0];
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    assert_eq!(frames(&mut h, &[a])[0], hidden_before, "the hidden layer stays");
}

#[test]
fn three_type_layers_keep_the_active_layer_alone() {
    let (mut h, [a, b, c]) = harness();
    select(&mut h, &[a, b, c]);
    let before = frames(&mut h, &[a, b, c]);
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    let after = frames(&mut h, &[a, b, c]);
    assert_eq!(after[0], before[0], "the first layer stays");
    assert_eq!(after[1], before[1], "the second layer stays");
    assert_ne!(after[2], before[2], "the active layer moved");
}
