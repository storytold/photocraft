//! #28440: the Layers panel's rename field stores the name as typed, spaces at its start and end and a name of only
//! spaces included; an emptied field keeps the old name and adds no history state.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id};

fn press(h: &mut H, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
}

/// Renames a layer called "Old" to `typed` in its row's field; its name afterwards and the history states added.
fn renamed_to(typed: &str) -> (String, Vec<String>) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Old"})).unwrap();
    let mut h = harness(s);
    let id = layer_id(h.state(), "Old");
    let before = h.state().session.active().unwrap().history.entries().len();
    h.state_mut().layers_rename = Some(id);
    h.run_steps(4);
    // The field opens with the whole name selected.
    if typed.is_empty() {
        press(&mut h, Key::Backspace);
    } else {
        h.event(Event::Text(typed.to_owned()));
        h.run_steps(2);
    }
    let fields: Vec<String> = h.query_all_by_role(Role::TextInput).map(|node| node.accesskit_node().value().unwrap_or_default().to_string()).collect();
    assert!(fields.iter().any(|value| value == typed) && !fields.contains(&"Old".to_owned()), "the field holds {typed:?}: {fields:?}");
    press(&mut h, Key::Enter);
    let st = h.state().session.active().unwrap();
    let added = st.history.entries().iter().skip(before).cloned().collect();
    (st.doc.layer(id).unwrap().name.clone(), added)
}

#[test]
fn the_rename_field_keeps_outer_spaces_and_takes_a_name_of_only_spaces() {
    for typed in ["  a b  ", "   "] {
        assert_eq!(renamed_to(typed), (typed.to_owned(), vec!["Name Change".to_owned()]), "typed {typed:?}");
    }
}

#[test]
fn an_emptied_rename_field_keeps_the_old_name_and_adds_no_history_state() {
    assert_eq!(renamed_to(""), ("Old".to_owned(), Vec::new()));
}
