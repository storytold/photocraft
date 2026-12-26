//! The keys and the text of the Layers panel's name field. Shift+Enter, Ctrl+Enter (#28443) and Down (#28445) do
//! nothing in it, as in the reference application, so Escape still brings the old name back; the field stores the name
//! as typed, and an emptied one keeps the old name (#28440). Which keys the field ignores is craft-layers' own test;
//! here the real window asks for it.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id};

/// The window on the layers "Top" and "Low" over the Background, with the name field open on "Top".
fn renaming() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    for name in ["Low", "Top"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    let mut h = harness(s);
    open_field(&mut h, "Top");
    h
}

fn open_field(h: &mut H, name: &str) {
    h.state_mut().layers_rename = Some(layer_id(h.state(), name));
    h.run_steps(4);
    assert_eq!(field(h).as_deref(), Some(name), "the name field is open");
}

/// The text of the open name field.
fn field(h: &H) -> Option<String> {
    h.query_all_by_role(Role::TextInput).find(|node| node.is_focused()).and_then(|node| node.accesskit_node().value())
}

fn type_text(h: &mut H, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

fn press(h: &mut H, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(4);
}

/// The active layer's name and the history states.
fn state(h: &H) -> (String, Vec<String>) {
    let st = h.state().session.active().unwrap();
    (st.doc.layer(st.active_layer.unwrap()).unwrap().name.to_string(), st.history.entries().to_vec())
}

#[test]
fn shift_enter_ctrl_enter_and_down_leave_the_name_field_open() {
    // The Control key of macOS is a key of its own and still commits.
    let ctrl = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::CTRL | Modifiers::COMMAND };
    let mut h = renaming();
    type_text(&mut h, "New");
    let before = state(&h);
    for (mods, key) in [(Modifiers::SHIFT, Key::Enter), (ctrl, Key::Enter), (Modifiers::NONE, Key::ArrowDown)] {
        press(&mut h, mods, key);
        assert_eq!(field(&h).as_deref(), Some("New"), "{mods:?} {key:?}: the field stays open with the typed name");
        assert_eq!(state(&h), before, "{mods:?} {key:?}: the same layer, nothing committed");
    }
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(field(&h), None, "Escape closes the field");
    assert_eq!(state(&h), before, "Escape keeps the old name");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(state(&h).0, "Low", "the list has its arrow keys back");
}

#[test]
fn the_name_field_keeps_outer_spaces_and_an_emptied_one_keeps_the_old_name() {
    let mut h = renaming();
    let mut expected = state(&h).1;
    for typed in ["  a b  ", "   "] {
        type_text(&mut h, typed);
        press(&mut h, Modifiers::NONE, Key::Enter);
        expected.push("Name Change".to_owned());
        assert_eq!(field(&h), None, "Enter closes the field");
        assert_eq!(state(&h), (typed.to_owned(), expected.clone()), "typed {typed:?}");
        // The field opens with the whole name selected.
        open_field(&mut h, typed);
    }
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(field(&h).as_deref(), Some(""), "the field is empty");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(field(&h), None, "Enter closes the field");
    assert_eq!(state(&h), ("   ".to_owned(), expected), "an emptied field renames nothing");
}
