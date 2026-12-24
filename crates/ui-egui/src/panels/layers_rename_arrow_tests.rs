//! #28445: the Down arrow does nothing in the Layers panel's name field, as in the reference application: the field
//! stays open on its layer with the typed text. On the list with no open field it still selects the next layer. The real
//! window and the real keys.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id};

/// The window on the layers "Top" and "Low" over the Background, with the name field open on "Top".
fn renaming() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    for name in ["Low", "Top"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    let mut h = harness(s);
    h.state_mut().layers_rename = Some(layer_id(h.state(), "Top"));
    h.run_steps(4);
    assert_eq!(field(&h).as_deref(), Some("Top"), "the name field is open");
    h
}

/// The text of the open name field.
fn field(h: &H) -> Option<String> {
    h.query_all_by_role(Role::TextInput).find(|node| node.is_focused()).and_then(|node| node.accesskit_node().value())
}

fn press(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(4);
}

/// The active layer's name and the number of history states.
fn state(h: &H) -> (String, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.layer(st.active_layer.unwrap()).unwrap().name.to_string(), st.history.entries().len())
}

#[test]
fn down_leaves_the_name_field_as_it_is() {
    for typed in [None, Some("New")] {
        let mut h = renaming();
        if let Some(text) = typed {
            h.event(Event::Text(text.into()));
            h.run_steps(2);
        }
        let before = state(&h);
        for _ in 0..2 {
            press(&mut h, Key::ArrowDown);
            assert_eq!(field(&h).as_deref(), typed.or(Some("Top")), "the field stays open with its text");
            assert_eq!(state(&h), before, "the same layer, no rename and no history state");
        }
        press(&mut h, Key::Enter);
        assert_eq!(state(&h).0, typed.unwrap_or("Top"), "Enter still commits the text on the same layer");
    }
}

#[test]
fn down_on_the_list_selects_the_next_layer_after_a_rename() {
    let mut h = renaming();
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Escape);
    assert_eq!(field(&h), None, "Escape closes the field");
    press(&mut h, Key::ArrowDown);
    assert_eq!(state(&h).0, "Low", "the list has its arrow keys back");
}
