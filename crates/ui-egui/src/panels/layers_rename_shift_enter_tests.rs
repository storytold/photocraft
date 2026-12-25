//! #28443: Shift+Enter and Ctrl+Enter do nothing in the Layers panel's name field, so Escape still brings the old name
//! back. Enter and Alt+Enter commit. The real window and the real keys.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness};

/// The window with the name field open on the layer "Old" and "New" typed into it.
fn typed() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Old"})).unwrap();
    let mut h = harness(s);
    h.state_mut().layers_rename = h.state().session.active().unwrap().active_layer;
    h.run_steps(4);
    h.event(Event::Text("New".into()));
    h.run_steps(2);
    assert!(field_open(&h), "the name field is open with the typed name");
    h
}

fn field_open(h: &H) -> bool {
    h.query_all_by_role(Role::TextInput).any(|node| node.accesskit_node().value().as_deref() == Some("New"))
}

fn press(h: &mut H, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(4);
}

/// The active layer's name and the number of history states.
fn state(h: &H) -> (String, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.layer(st.active_layer.unwrap()).unwrap().name.to_string(), st.history.entries().len())
}

#[test]
fn shift_enter_and_ctrl_enter_leave_the_name_field_as_it_is() {
    // The Control key of macOS is a key of its own and still commits.
    let ctrl = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::CTRL };
    for mods in [Modifiers::SHIFT, ctrl, Modifiers::COMMAND] {
        let mut h = typed();
        let before = state(&h);
        press(&mut h, mods, Key::Enter);
        assert!(field_open(&h), "{mods:?}: the field stays open with the typed name");
        assert_eq!(state(&h), before, "{mods:?}: nothing is committed");
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert!(!field_open(&h), "{mods:?}: Escape closes the field");
        assert_eq!(state(&h), before, "{mods:?}: Escape keeps the old name");
    }
}

#[test]
fn enter_and_alt_enter_commit_the_name() {
    for mods in [Modifiers::NONE, Modifiers::ALT] {
        let mut h = typed();
        let (_, states) = state(&h);
        press(&mut h, mods, Key::Enter);
        assert!(!field_open(&h), "{mods:?}: the field closes");
        assert_eq!(state(&h), ("New".to_owned(), states + 1), "{mods:?}");
    }
}
