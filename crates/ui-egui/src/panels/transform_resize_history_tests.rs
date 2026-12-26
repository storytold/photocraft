//! #31694: a new W or H for a pixel layer in Properties › Transform is one History step named "Resize", as in the
//! reference application; a new X or Y stays "Move".

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured document: 800 × 600 px at 72 ppi, white Background, a pixel layer filled over 100,100 to 300,250.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
        app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
        app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(5);
    h
}

/// Where the panel's `label` field stands: below the options bar, which may have fields of the same names.
fn field_at(h: &H, label: &str) -> Pos2 {
    let node = h.query_all_by_role_and_label(egui::accesskit::Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
    node.unwrap_or_else(|| panic!("the panel's {label} field")).rect().center()
}

fn type_into(h: &mut H, field: &str, text: &str) {
    let pos = field_at(h, field);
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
fn a_new_width_or_height_is_one_resize_step_and_a_new_x_stays_move() {
    let mut h = harness();
    for (field, text, name) in [("Width", "300", "Resize"), ("Height", "100", "Resize"), ("X position", "50", "Move")] {
        let (before, _) = last_step(&h);
        type_into(&mut h, field, text);
        assert_eq!(last_step(&h), (before + 1, Some(name.to_owned())), "{field} {text}");
    }
}

/// A pixel layer linked to another is resized with its partner in one box, which is more than the one layer measured:
/// that step keeps its "Free Transform" name.
#[test]
fn a_new_width_of_a_linked_pixel_layer_keeps_free_transform() {
    let mut h = harness();
    let app = h.state_mut();
    let first = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({"name": "Partner"})).unwrap();
    app.run("select.rect", json!({"x": 400, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    h.run_steps(5);
    let (before, _) = last_step(&h);
    type_into(&mut h, "Width", "300");
    assert_eq!(last_step(&h), (before + 1, Some("Free Transform".to_owned())));
}
