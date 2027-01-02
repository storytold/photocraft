//! #31368: a new X or Y for a smart object in Properties › Transform is one History step named "Free Transform", as in
//! the reference application; an unchanged value adds none, and a pixel layer's move stays "Move".

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured document: 800 × 600 px at 72 ppi with a 150 × 150 px layer at 400,100, made a smart object when `smart`.
fn harness(smart: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Object"})).unwrap();
    app.run("select.rect", json!({"x": 400, "y": 100, "width": 150, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    app.ui.tool = Tool::Move;
    super::properties_transform_live_tests::properties_alone(app)
}

/// The panel's `label` field.
fn field(h: &H, label: &str) -> (Pos2, f64) {
    let node = h.query_all_by_role_and_label(Role::SpinButton, label).next();
    let node = node.unwrap_or_else(|| panic!("the panel's {label} field"));
    (node.rect().center(), node.accesskit_node().numeric_value().unwrap_or_else(|| panic!("{label} shows no value")))
}

fn type_into(h: &mut H, label: &str, text: &str) {
    let (pos, _) = field(h, label);
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// How many steps the History has, and the name of the last.
fn last_step(h: &H) -> (usize, Option<String>) {
    let d = h.state().session.active().unwrap();
    (d.history.past_len(), d.history.undo_label().map(str::to_owned))
}

#[test]
fn a_smart_object_moved_by_x_is_one_free_transform_step() {
    let mut h = harness(true);
    assert_eq!(field(&h, "X position").1, 400.0);
    let (before, _) = last_step(&h);
    type_into(&mut h, "X position", "250");
    assert_eq!(last_step(&h), (before + 1, Some("Free Transform".to_owned())));
    assert_eq!(field(&h, "X position").1, 250.0, "the left edge moved to 250");
    assert_eq!(field(&h, "Y position").1, 100.0, "and stayed at the same height");
    // The same value again is no edit.
    type_into(&mut h, "X position", "250");
    assert_eq!(last_step(&h).0, before + 1, "an unchanged value adds no step");
}

#[test]
fn a_pixel_layer_moved_by_x_stays_move() {
    let mut h = harness(false);
    let (before, _) = last_step(&h);
    type_into(&mut h, "X position", "250");
    assert_eq!(last_step(&h), (before + 1, Some("Move".to_owned())));
}
