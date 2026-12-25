//! #31390: an arrowhead edit in the Properties panel is one History step named after the field, Change Arrowhead
//! Start, End, Width, Length or Concavity, as in the reference application; the panel used to send all five values
//! and record "Edit Shape".

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::shape_properties;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document with a line made by `shape.create` with `extra`, its Properties panel shown.
fn properties(extra: Value) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let mut params = json!({"kind": "line", "from": [400, 300], "to": [600, 300], "weight": 4});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let id = LayerId(app.run("shape.create", params).unwrap()["layer"].as_u64().unwrap());
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(400.0, 900.0)).build_ui_state(move |ui, app| shape_properties(app, ui, id), app);
    h.run_steps(4);
    h
}

/// How many steps the History has, and the name of the last.
fn last_step(h: &H) -> (usize, Option<String>) {
    let d = h.state().session.active().unwrap();
    (d.history.past_len(), d.history.undo_label().map(str::to_owned))
}

fn tick(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_steps(3);
}

fn type_into(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

#[test]
fn each_arrowhead_field_is_one_step_named_after_it() {
    let mut h = properties(json!({"arrowEnd": true, "arrowWidth": 5, "arrowLength": 10}));
    let edits: [(&str, Option<&str>, &str); 5] = [
        ("Start", None, "Change Arrowhead Start"),
        ("Width", Some("30"), "Change Arrowhead Width"),
        ("Length", Some("0"), "Change Arrowhead Length"),
        ("Concavity", Some("20"), "Change Arrowhead Concavity"),
        ("End", None, "Change Arrowhead End"),
    ];
    for (field, typed, name) in edits {
        let (before, _) = last_step(&h);
        match typed {
            Some(text) => type_into(&mut h, field, text),
            None => tick(&mut h, field),
        }
        assert_eq!(last_step(&h), (before + 1, Some(name.to_owned())), "{field}");
    }
}
