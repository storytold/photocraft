//! #31117: Letters and spaces typed one after another, with nothing else in between, are one
//! step for Undo and one for Redo. After undoing the first typing in a new text the placeholder is
//! selected again. Typing separated by a caret move, a deletion or a formatting change still gives
//! separate steps; committing still leaves one history state.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::tools::type_tool::PLACEHOLDER;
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

fn new_text(h: &mut H) -> u64 {
    h.state_mut().ui.tool = Tool::Type;
    for e in [ToolEvent::Down { x: 40.0, y: 120.0, pressure: 1.0 }, ToolEvent::Up { x: 40.0, y: 120.0 }] {
        tool_event(h.state_mut(), e, Modifiers::NONE);
    }
    h.run_steps(2);
    h.state().ui.text_edit.as_ref().expect("the click opens a new text").layer
}

#[test]
fn consecutive_typing_is_one_step_and_the_placeholder_is_selected_again() {
    let mut h = harness();
    let base = states(&h);
    let id = new_text(&mut h);
    assert_eq!(text(&h, id).as_deref(), Some(PLACEHOLDER), "the new text starts with the placeholder");
    typed(&mut h, "abc");
    typed(&mut h, " ");
    typed(&mut h, "def");
    assert_eq!(text(&h, id).as_deref(), Some("abc def"));

    // One Undo takes back all three inputs at once and leaves the placeholder selected.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some(PLACEHOLDER), "one Undo takes back the whole typed text");
    let ed = h.state().ui.text_edit.as_ref().expect("the text stays open");
    assert!(ed.layer == id, "the text stays open for editing");
    assert_eq!((ed.anchor, ed.caret), (0, PLACEHOLDER.chars().count()), "the placeholder is selected again");

    // Shift+Ctrl+Z brings it back as one step, and typing replaces the selected placeholder.
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("abc def"), "Redo puts the whole typed text back");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    typed(&mut h, "X");
    assert_eq!(text(&h, id).as_deref(), Some("X"), "typing replaces the selected placeholder");

    // The session is still one history state after commit.
    super::super::commit(h.state_mut());
    h.run_steps(2);
    assert_eq!(states(&h), base + 1, "committing leaves one history state");
}

#[test]
fn typing_split_by_a_deletion_or_a_formatting_change_is_separate_steps() {
    // A deletion breaks the chain.
    let mut h = harness();
    let id = new_text(&mut h);
    typed(&mut h, "Hello");
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(text(&h, id).as_deref(), Some("Hell"));
    typed(&mut h, "o");
    typed(&mut h, "!");
    assert_eq!(text(&h, id).as_deref(), Some("Hello!"));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hell"), "one Undo takes back the typing after the deletion");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hello"), "another Undo brings back what the deletion removed");

    // A formatting change breaks the chain too.
    let mut h = harness();
    let id = new_text(&mut h);
    typed(&mut h, "Hello");
    let app = h.state_mut();
    app.run(
        "type.edit",
        json!({"layer": id, "runs": [{"start": 0, "end": 5, "size": 30}], "coalesce": app.ui.text_edit.as_ref().map(|ed| ed.session.clone())}),
    )
    .unwrap();
    typed(&mut h, "!");
    assert_eq!(text(&h, id).as_deref(), Some("Hello!"));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hello"), "typing after the formatting change is its own step");
}

#[test]
fn typing_after_a_caret_move_elsewhere_is_its_own_step() {
    let mut h = harness();
    let id = new_text(&mut h);
    typed(&mut h, "Hello");
    // Move the caret into the word and type there: it does not continue the typing at the end.
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    typed(&mut h, "X");
    assert_eq!(text(&h, id).as_deref(), Some("HeXllo"));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hello"), "the typing at the moved caret is its own step");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some(PLACEHOLDER), "the first typing is still one step");
}

#[test]
fn typing_in_a_reopened_existing_text_joins_and_undo_keeps_the_caret_at_the_changed_end() {
    let mut h = harness();
    let id = h.state_mut().run("type.create", json!({"x": 40, "y": 120, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let app = h.state_mut();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the session starts");
    (ed.anchor, ed.caret) = (2, 2);
    h.run_steps(2);
    // The session's first change is the history state's own; the typing after it joins into one
    // step.
    typed(&mut h, "!");
    typed(&mut h, "a");
    typed(&mut h, "b");
    typed(&mut h, "c");
    assert_eq!(text(&h, id).as_deref(), Some("Hi!abc"));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h, id).as_deref(), Some("Hi!"), "the inputs after the session's first change went back in one step");
    let ed = h.state().ui.text_edit.as_ref().expect("the existing text stays open");
    assert_eq!((ed.anchor, ed.caret), (3, 3), "the caret is at the end of what changed");
}
