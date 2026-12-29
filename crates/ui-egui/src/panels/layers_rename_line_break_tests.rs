//! #28442: the Layers panel's name field keeps the first line of entered text, so no line break gets into a layer's name.
//! The real window and the real keys.

use egui::{Event, ImeEvent, Key, Modifiers};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness};

fn name(h: &H) -> String {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.to_string()
}

/// The name of a layer after `event` reaches its open name field and Enter commits it.
fn renamed_by(event: Event) -> String {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Old"})).unwrap();
    let mut h = harness(s);
    h.state_mut().layers_rename = h.state().session.active().unwrap().active_layer;
    h.run_steps(4);
    h.event(event);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::NONE, Key::Enter);
    h.run_steps(4);
    name(&h)
}

#[test]
fn entered_text_keeps_its_first_line_and_its_tabs() {
    let lines = || "one\ttab\ntwo\nthree".to_owned();
    for event in [Event::Paste(lines()), Event::Text(lines()), Event::Ime(ImeEvent::Commit(lines()))] {
        assert_eq!(renamed_by(event.clone()), "one\ttab", "{event:?}");
    }
}

/// Such text has no first line to keep; its breaks become spaces, and the name keeps an outer space like any typed one.
#[test]
fn text_that_starts_with_a_line_break_puts_none_in_the_name() {
    let lines = || "\none\ntwo".to_owned();
    for event in [Event::Paste(lines()), Event::Text(lines()), Event::Ime(ImeEvent::Commit(lines()))] {
        assert_eq!(renamed_by(event.clone()), " one two", "{event:?}");
    }
}
