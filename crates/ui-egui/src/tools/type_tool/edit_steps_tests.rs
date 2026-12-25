//! #16374: Undo while a new text is being edited takes back the last change, not the whole text,
//! and Redo puts it back; the session still ends as one history state.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::tools::type_tool::host::type_text;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    // The whole app: its frame hook hands the keys to the framework's runtime.
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h
}

fn text(h: &H, id: u64) -> Option<String> {
    match &h.state().session.active().unwrap().doc.layer(LayerId(id))?.content {
        LayerContent::Text(t) => Some(t.text.clone()),
        _ => None,
    }
}

fn states(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
}

fn typed(h: &mut H, s: &str) {
    type_text(h.state_mut(), s);
    h.run_steps(2);
}

#[test]
fn undo_while_editing_new_text_takes_back_only_the_last_change() {
    let mut h = harness();
    let base = states(&h);
    h.state_mut().ui.tool = Tool::Type;
    for e in [ToolEvent::Down { x: 40.0, y: 120.0, pressure: 1.0 }, ToolEvent::Up { x: 40.0, y: 120.0 }] {
        tool_event(h.state_mut(), e, Modifiers::NONE);
    }
    h.run_steps(2);
    let id = h.state().ui.text_edit.as_ref().expect("the click opens a new text").layer;
    // Typing separated by a deletion is a step of its own (#31117): "HelloX" is one step, then
    // deleting and typing "X" again makes another.
    typed(&mut h, "HelloX");
    press(&mut h, Modifiers::NONE, Key::Backspace);
    typed(&mut h, "X");
    assert_eq!(text(&h, id).as_deref(), Some("HelloX"));

    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hello"), "Undo takes back the mistake, not the text");
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.layer == id), "the text stays open for editing");

    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("HelloX"), "Redo puts the change back");

    press(&mut h, Modifiers::COMMAND, Key::Z);
    typed(&mut h, "!");
    assert_eq!(text(&h, id).as_deref(), Some("Hello!"), "typing goes on at the caret the Undo left");

    super::super::commit(h.state_mut());
    h.run_steps(2);
    assert_eq!(states(&h), base + 1, "the session is still one history state");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&h, id), None, "after the commit one Undo takes the whole new text back");
}
