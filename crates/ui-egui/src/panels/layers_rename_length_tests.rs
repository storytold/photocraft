//! #28441: the Layers panel's name field keeps the first 255 UTF-16 units of entered text, without a message. A longer
//! name, which `layer.renameLayer` still gives, is not cut by opening and leaving the field. The real window and the real
//! keys.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness};

/// The window with the name field open on the active layer, called `name`.
fn renaming(name: &str) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Layer"})).unwrap();
    s.execute("layer.renameLayer", json!({"name": name})).unwrap();
    let mut h = harness(s);
    h.state_mut().layers_rename = h.state().session.active().unwrap().active_layer;
    h.run_steps(4);
    assert!(field_open(&h, name), "the name field is open with the whole name");
    h
}

fn field_open(h: &H, text: &str) -> bool {
    h.query_all_by_role(Role::TextInput).any(|node| node.accesskit_node().value().as_deref() == Some(text))
}

fn press(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(4);
}

fn name(h: &H) -> String {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.to_string()
}

#[test]
fn typed_and_pasted_text_keeps_its_first_255_units_without_a_message() {
    let long = "0123456789".repeat(30);
    for event in [Event::Text(long.clone()), Event::Paste(long.clone())] {
        let mut h = renaming("Old");
        let notices = h.state().ui.notices.len();
        h.event(event.clone());
        h.run_steps(2);
        assert!(field_open(&h, &long[..255]), "the field shows what it keeps");
        press(&mut h, Key::Enter);
        assert_eq!(name(&h), long[..255], "{event:?}");
        assert!(h.state().ui.notices.len() == notices && !h.state().ui.status_error, "no message");
    }
}

#[test]
fn a_longer_name_from_the_command_survives_opening_and_leaving_the_field() {
    let long = "x".repeat(300);
    for key in [Key::Enter, Key::Escape] {
        let mut h = renaming(&long);
        press(&mut h, key);
        assert!(!field_open(&h, &long), "{key:?} closes the field");
        assert_eq!(name(&h), long, "{key:?}");
    }
}
