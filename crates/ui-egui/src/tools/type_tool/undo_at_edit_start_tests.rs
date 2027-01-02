//! #31118: With a new text open and all its typing undone, Ctrl+Z changes nothing: the layer, the
//! open edit and the document history stay as they are. Undo is greyed in the Edit menu then and
//! Redo is enabled; Shift+Ctrl+Z brings the typed text back; after committing one Ctrl+Z takes
//! back the whole new layer.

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

/// Starts a new point text with a click and returns its layer id.
fn new_text(h: &mut H) -> u64 {
    h.state_mut().ui.tool = Tool::Type;
    for e in [ToolEvent::Down { x: 40.0, y: 120.0, pressure: 1.0 }, ToolEvent::Up { x: 40.0, y: 120.0 }] {
        tool_event(h.state_mut(), e, Modifiers::NONE);
    }
    h.run_steps(2);
    h.state().ui.text_edit.as_ref().expect("the click opens a new text").layer
}

#[test]
fn undo_at_the_start_of_a_new_text_changes_nothing_and_redo_brings_the_typing_back() {
    let mut h = harness();
    let id = new_text(&mut h);
    let placeholder = text(&h, id).expect("the placeholder text");
    typed(&mut h, "abc def");
    assert_eq!(text(&h, id).as_deref(), Some("abc def"));

    // First Undo brings the placeholder back.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some(placeholder.as_str()), "the first Undo brings the placeholder back");
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.layer == id), "the text stays open");
    assert!(!crate::menus::is_enabled(h.state(), "edit.undo"), "Undo is greyed at the start");
    assert!(crate::menus::is_enabled(h.state(), "edit.redo"), "Redo is enabled");

    // Nothing left to take back: Undo does nothing at all.
    let before_doc = h.state().session.active().unwrap().doc.clone();
    let before_states = states(&h);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    let st = h.state().session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &before_doc), "the document is unchanged");
    assert_eq!(states(&h), before_states, "the document history is unchanged");
    assert_eq!(text(&h, id).as_deref(), Some(placeholder.as_str()), "the text stays the placeholder");
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.layer == id), "the edit stays open");
    assert!(!crate::menus::is_enabled(h.state(), "edit.undo"), "Undo stays greyed");

    // Shift+Ctrl+Z brings the typed text back.
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("abc def"), "Redo puts the typed text back");
    assert!(crate::menus::is_enabled(h.state(), "edit.undo"), "Undo is live again");

    // After committing, one Ctrl+Z takes back the whole new layer.
    super::super::commit(h.state_mut());
    h.run_steps(2);
    assert_eq!(text(&h, id).as_deref(), Some("abc def"));
    let app = h.state_mut();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&h, id), None, "one Undo takes the new layer back");
}

/// A new text made with an antialiasing other than Sharp has the antialiasing as its first session step.
fn new_smooth_text(h: &mut H) -> u64 {
    h.state_mut().ui.tool_options.type_aa = "smooth".into();
    new_text(h)
}

#[test]
fn undo_removes_a_new_smooth_text_nothing_was_typed_in() {
    let mut h = harness();
    let id = new_smooth_text(&mut h);
    let placeholder = text(&h, id).expect("the placeholder text");

    // The first Undo takes the antialiasing step back and keeps the text open.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some(placeholder.as_str()));
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.layer == id), "the text stays open");

    // Nothing was typed: Undo is live and goes to the history, which removes the new layer.
    assert!(crate::menus::is_enabled(h.state(), "edit.undo"), "Undo is not greyed when nothing was typed");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id), None, "Undo takes the untyped new text back");
}

#[test]
fn undo_at_the_start_of_a_new_smooth_text_changes_nothing_once_its_typing_is_undone() {
    let mut h = harness();
    let id = new_smooth_text(&mut h);
    let placeholder = text(&h, id).expect("the placeholder text");
    typed(&mut h, "abc");

    // The typing, then the antialiasing step, are taken back.
    for _ in 0..8 {
        if text(&h, id).as_deref() == Some(placeholder.as_str()) && !crate::menus::is_enabled(h.state(), "edit.undo") {
            break;
        }
        press(&mut h, Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(text(&h, id).as_deref(), Some(placeholder.as_str()));
    assert!(!crate::menus::is_enabled(h.state(), "edit.undo"), "Undo is greyed once the typing is undone");
    let before_states = states(&h);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(states(&h), before_states, "the document history is unchanged");
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.layer == id), "the edit stays open");
    assert_eq!(text(&h, id).as_deref(), Some(placeholder.as_str()), "the layer is kept");
}

#[test]
fn redo_uses_document_history_when_the_new_text_has_no_session_step() {
    let mut h = harness();
    let id = new_text(&mut h);
    let opacity = |h: &H| h.state().session.active().unwrap().doc.layer(LayerId(id)).unwrap().opacity;
    let initial_opacity = opacity(&h);
    h.state_mut().run("layer.setProps", json!({"layer": id, "opacity": 0.5})).unwrap();
    let changed_opacity = opacity(&h);
    assert_ne!(changed_opacity, initial_opacity);

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(opacity(&h), initial_opacity);
    assert!(h.state().ui.text_edit.as_ref().is_some_and(|ed| ed.created && ed.layer == id), "the new text is still open");
    assert!(crate::menus::is_enabled(h.state(), "edit.redo"), "Redo is available from the document history");

    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(opacity(&h), changed_opacity, "Redo restores the layer opacity change");
}
