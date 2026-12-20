use serde_json::{Value, json};

use photocraft_doc::{LayerContent, LayerId};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s
}

fn text(s: &Session, id: u64) -> String {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        other => panic!("{}", other.kind_name()),
    }
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn append(s: &mut Session, id: u64, key: &str, typed: &str) {
    let at = text(s, id).chars().count();
    s.execute("type.edit", json!({"layer": id, "replace": {"start": at, "end": at, "text": typed}, "coalesce": key})).unwrap();
}

fn step(s: &mut Session, key: &str, direction: &str) -> Value {
    s.execute("type.editStep", json!({"session": key, "direction": direction})).unwrap()
}

/// Inside a session, a step back takes back only the last change and a step forward puts it back;
/// the session stays one history state throughout, and the layer it made stays.
#[test]
fn steps_take_back_and_restore_the_last_change_inside_one_state() {
    let mut s = session();
    let base = states(&s);
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    append(&mut s, id, "type-1", "X");
    assert_eq!(states(&s), base + 1, "one state for the session");

    assert_eq!(step(&mut s, "type-1", "back")["stepped"], true);
    assert_eq!(text(&s, id), "Hello", "the last change went, the one before stays");
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], true);
    assert_eq!(text(&s, id), "", "back to the empty new text, the layer kept");
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], false, "nothing before the session's first state");
    assert!(s.active().unwrap().doc.layer(LayerId(id)).is_some());

    step(&mut s, "type-1", "forward");
    step(&mut s, "type-1", "forward");
    assert_eq!(text(&s, id), "HelloX");
    assert_eq!(states(&s), base + 1, "stepping adds no state");

    // A change after a step back drops the steps forward.
    step(&mut s, "type-1", "back");
    append(&mut s, id, "type-1", "!");
    assert_eq!(text(&s, id), "Hello!");
    assert_eq!(step(&mut s, "type-1", "forward")["stepped"], false);

    // The history still takes the whole session back in one Undo.
    assert!(s.undo());
    assert!(s.active().unwrap().doc.layer(LayerId(id)).is_none());
}

/// Only the session whose state is the latest steps: another session's key, a later edit outside
/// it, and an Undo of its state leave nothing to step.
#[test]
fn only_the_latest_open_session_has_steps() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "!");
    assert_eq!(step(&mut s, "type-2", "back")["stepped"], false, "another session's key");

    s.execute("type.create", json!({"x": 10, "y": 80, "text": "Other", "size": 20})).unwrap();
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], false, "an edit outside the session");
    assert_eq!(text(&s, id), "Hi!");

    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "!");
    assert!(s.undo());
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], false, "the session's state was undone");

    // A coalesced edit that is not a type session (a brush or slider drag) keeps nothing.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    for size in [30, 40] {
        s.execute("type.setStyle", json!({"layer": id, "size": size, "coalesce": "drag"})).unwrap();
    }
    assert_eq!(step(&mut s, "drag", "back")["stepped"], false);
}

/// A step keeps the file's current name: Save As renames outside history, as Undo leaves it.
#[test]
fn a_step_keeps_the_name_save_as_gave() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    let st = s.active_mut().unwrap();
    std::sync::Arc::make_mut(st.doc_mut()).name = "Renamed".into();
    step(&mut s, "type-1", "back");
    assert_eq!(s.active().unwrap().doc.name, "Renamed");
    step(&mut s, "type-1", "forward");
    assert_eq!(s.active().unwrap().doc.name, "Renamed");
}

/// The texts a replay of the journal makes: the journal is what an action recording keeps.
fn replayed(s: &Session) -> Vec<String> {
    let mut r = crate::session();
    for (id, p) in s.journal.clone() {
        r.execute(&id, p).unwrap();
    }
    let doc = &r.active().unwrap().doc;
    doc.walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Text(t) => Some(t.text.clone()),
            _ => None,
        })
        .collect()
}

/// Steps back and forward leave the journal, and with it a recording, with the text the user
/// sees: the undone keystrokes do not come back when it plays.
#[test]
fn the_journal_follows_the_steps() {
    // A new text: its keystrokes fold into its own entry.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    append(&mut s, id, "type-1", "X");
    step(&mut s, "type-1", "back");
    assert_eq!(replayed(&s), [text(&s, id)], "the undone keystroke is not replayed");
    step(&mut s, "type-1", "forward");
    assert_eq!(replayed(&s), [text(&s, id)], "the redone keystroke is");

    // An existing text, after another step: each change is an entry of its own.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.create", json!({"x": 10, "y": 80, "text": "Other", "size": 20})).unwrap();
    append(&mut s, id, "type-2", "!");
    s.execute("type.edit", json!({"layer": id, "replace": {"start": 3, "end": 3, "text": "?"}, "coalesce": "type-2"})).unwrap();
    step(&mut s, "type-2", "back");
    assert_eq!(text(&s, id), "Hi!");
    assert!(replayed(&s).contains(&"Hi!".to_string()), "{:?}", s.journal);
    step(&mut s, "type-2", "forward");
    assert!(replayed(&s).contains(&"Hi!?".to_string()), "{:?}", s.journal);
}

/// A step takes its own change's entry out of the journal even when an entry journaled outside
/// history (a new swatch) came after it; that entry stays.
#[test]
fn a_step_takes_its_own_entry_past_a_later_one() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.create", json!({"x": 10, "y": 80, "text": "Other", "size": 20})).unwrap();
    append(&mut s, id, "type-2", "!");
    append(&mut s, id, "type-2", "?");
    s.execute("swatches.add", json!({"color": {"model": "rgb", "values": [255, 0, 0]}})).unwrap();
    let swatch = s.journal.last().cloned().unwrap();
    assert_eq!(swatch.0, "swatches.add", "the swatch is journaled: {:?}", s.journal);

    assert_eq!(step(&mut s, "type-2", "back")["stepped"], true);
    assert_eq!(text(&s, id), "Hi!");
    assert!(replayed(&s).contains(&"Hi!".to_string()), "{:?}", s.journal);
    assert!(s.journal.contains(&swatch), "the later entry stays");
    step(&mut s, "type-2", "forward");
    assert!(replayed(&s).contains(&"Hi!?".to_string()), "{:?}", s.journal);

    // A new text: its own entry takes the text after a step past the later entry too.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    append(&mut s, id, "type-1", "X");
    s.execute("swatches.add", json!({"color": {"model": "rgb", "values": [255, 0, 0]}})).unwrap();
    let swatch = s.journal.last().cloned().unwrap();
    step(&mut s, "type-1", "back");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);
    assert_eq!(s.journal.last(), Some(&swatch), "the later entry stays where it was");
    step(&mut s, "type-1", "forward");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);

    // Keystrokes folded into the new text's entry: no entry of their own to take out, so the step
    // sets the entry's text again, past the later entry.
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    type_folded(&mut s, "type-1", "Hello");
    type_folded(&mut s, "type-1", "X");
    s.execute("swatches.add", json!({"color": {"model": "rgb", "values": [255, 0, 0]}})).unwrap();
    let swatch = s.journal.last().cloned().unwrap();
    assert_eq!(replayed(&s), ["HelloX"], "the keystrokes folded: {:?}", s.journal);
    step(&mut s, "type-1", "back");
    assert_eq!(text(&s, id), "Hello");
    assert_eq!(replayed(&s), ["Hello"], "{:?}", s.journal);
    assert_eq!(s.journal.last(), Some(&swatch), "the later entry stays where it was");
    step(&mut s, "type-1", "forward");
    assert_eq!(replayed(&s), ["HelloX"], "{:?}", s.journal);
}

/// Type into the active text layer the way keystrokes fold into its new text's entry: no `layer`.
fn type_folded(s: &mut Session, key: &str, typed: &str) {
    let id = s.active().unwrap().active_layer.unwrap().0;
    let at = text(s, id).chars().count();
    s.execute("type.edit", json!({"replace": {"start": at, "end": at, "text": typed}, "coalesce": key})).unwrap();
}

/// A step sets the text of its own session's new text entry, not another document's new text
/// journaled after it.
#[test]
fn a_step_keeps_another_documents_new_text_entry() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-A"})).unwrap()["layer"].as_u64().unwrap();
    type_folded(&mut s, "type-A", "Hello");
    type_folded(&mut s, "type-A", "X");
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 50, "text": "Other", "size": 20, "coalesce": "type-B"})).unwrap();
    s.execute("document.activate", json!({"offset": -1})).unwrap();

    assert_eq!(step(&mut s, "type-A", "back")["stepped"], true);
    assert_eq!(text(&s, id), "Hello");
    let created: Vec<_> = s.journal.iter().filter(|(c, _)| c == "type.create").map(|(_, p)| p["text"].clone()).collect();
    assert_eq!(created, [json!("Hello"), json!("Other")], "{:?}", s.journal);
}

/// Taking back a style change made while typing a new text lets the keystrokes taken back after
/// it leave the new text's entry too, as they would without the style change.
#[test]
fn a_style_step_taken_back_lets_the_keystrokes_fold_again() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    s.execute("type.setStyle", json!({"layer": id, "size": 30, "coalesce": "type-1"})).unwrap();
    step(&mut s, "type-1", "back");
    step(&mut s, "type-1", "back");
    assert_eq!(text(&s, id), "");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);
    step(&mut s, "type-1", "forward");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);
}

/// A recording that starts inside a session cannot take back the changes before it: they are
/// not in it, so stepping back would change the text with nothing recorded. Undo does the rest.
#[test]
fn a_recording_starts_after_the_steps() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.create", json!({"x": 10, "y": 80, "text": "Other", "size": 20})).unwrap();
    append(&mut s, id, "type-2", "!");
    append(&mut s, id, "type-2", "?");
    s.execute("actions.record", json!({"name": "Rec"})).unwrap();
    assert_eq!(step(&mut s, "type-2", "back")["stepped"], false);
    assert_eq!(text(&s, id), "Hi!?");

    // Changes made while recording still step.
    append(&mut s, id, "type-2", "#");
    assert_eq!(step(&mut s, "type-2", "back")["stepped"], true);
    assert_eq!(text(&s, id), "Hi!?");
}

/// A recording that takes what it has so far (switching tool recording) holds the changes before
/// that: they cannot be taken back with it unaware. Changes after it still step.
#[test]
fn a_recording_flush_ends_the_steps_before_it() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Rec"})).unwrap();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    append(&mut s, id, "type-1", "X");
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], false);
    assert_eq!(text(&s, id), "HelloX");

    append(&mut s, id, "type-1", "!");
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], true);
    assert_eq!(text(&s, id), "HelloX");
}

/// After a step back, the session's state is the text as it was left: Undo and Redo of the whole
/// state bring back that text, not the change taken back.
#[test]
fn history_redo_after_a_step_brings_back_the_stepped_text() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    append(&mut s, id, "type-1", "Hello");
    append(&mut s, id, "type-1", "X");
    step(&mut s, "type-1", "back");
    assert!(s.undo());
    assert!(s.redo());
    assert_eq!(text(&s, id), "Hello");
}

/// Purge › Undo (and All) takes an open type edit's steps with the state before it: they would
/// step back past what Undo can still reach.
#[test]
fn purging_undo_ends_the_steps() {
    for what in ["edit.purge.undo", "edit.purge.all"] {
        let mut s = session();
        let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
        append(&mut s, id, "type-1", "Hello");
        append(&mut s, id, "type-1", "X");
        s.execute(what, json!({})).unwrap();
        assert_eq!(step(&mut s, "type-1", "back")["stepped"], false, "{what}");
        assert_eq!(text(&s, id), "HelloX", "{what}");
    }
}

/// Purge › Histories counts the memory an open type edit's steps held among what it freed.
#[test]
fn purging_histories_counts_the_steps() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 40, "coalesce": "type-1"})).unwrap()["layer"].as_u64().unwrap();
    for word in ["Hello", " big", " world"] {
        append(&mut s, id, "type-1", word);
    }
    let held = s.active().unwrap().memory_bytes();
    let r = s.execute("edit.purge.histories", json!({})).unwrap();
    let freed = r["bytes"].as_u64().unwrap() as usize;
    assert!(freed > 0 && freed <= held, "{r}");
}

/// A step sets the new text's entry the session's keystrokes folded into even when the new text
/// was made without the session's key.
#[test]
fn a_step_sets_the_folded_entry_of_a_new_text_made_without_the_key() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    type_folded(&mut s, "type-1", "Hello");
    type_folded(&mut s, "type-1", "X");
    assert_eq!(step(&mut s, "type-1", "back")["stepped"], true);
    assert_eq!(text(&s, id), "Hello");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);
    step(&mut s, "type-1", "forward");
    assert_eq!(replayed(&s), [text(&s, id)], "{:?}", s.journal);
}

/// Whether each journal entry was a control client's (#25938).
fn origins(s: &Session) -> Vec<(String, bool)> {
    s.journal.iter().enumerate().map(|(i, (id, _))| (id.clone(), s.journal_automated(i))).collect()
}

fn as_control<T>(s: &mut Session, run: impl FnOnce(&mut Session) -> T) -> T {
    s.control_request = true;
    let out = run(s);
    s.control_request = false;
    out
}

/// A step takes its change's entry out and puts it back with the origin it had; the later entry a control client
/// journaled keeps its own, so the History Log neither logs it nor leaves out the user's typing.
#[test]
fn a_step_keeps_each_entrys_origin() {
    let mut s = session();
    let id = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    s.execute("type.create", json!({"x": 10, "y": 80, "text": "Other", "size": 20})).unwrap();
    append(&mut s, id, "type-2", "!");
    append(&mut s, id, "type-2", "?");
    as_control(&mut s, |s| s.execute("swatches.add", json!({"color": {"model": "rgb", "values": [255, 0, 0]}})).unwrap());
    let before = origins(&s);
    assert_eq!(before.last(), Some(&("swatches.add".to_string(), true)), "{before:?}");

    step(&mut s, "type-2", "back");
    let back = origins(&s);
    assert!(back.len() < before.len(), "the change's entry went out: {back:?}");
    assert_eq!(back.last(), Some(&("swatches.add".to_string(), true)), "the swatch stays the control client's: {back:?}");
    step(&mut s, "type-2", "forward");
    assert_eq!(origins(&s), before, "the change's entry came back as the user's");
}

/// A keystroke folds into the new text's entry only when both have one origin: a control client's keystroke into the
/// user's new text, or the user's into a control client's, is an entry of its own.
#[test]
fn keystrokes_fold_only_into_an_entry_of_their_own_origin() {
    for control_creates in [false, true] {
        let mut s = session();
        let create = |s: &mut Session| s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap();
        if control_creates {
            as_control(&mut s, create);
        } else {
            create(&mut s);
        }
        let entries = s.journal.len();
        if control_creates {
            type_folded(&mut s, "type-1", "Hello");
        } else {
            as_control(&mut s, |s| type_folded(s, "type-1", "Hello"));
        }
        let got = origins(&s);
        assert_eq!(got.len(), entries + 1, "the keystroke is an entry of its own: {got:?}");
        assert_eq!(got[entries - 1].1, control_creates, "the new text keeps its origin: {got:?}");
        assert_eq!(got[entries].1, !control_creates, "the keystroke keeps its own: {got:?}");
        assert_eq!(replayed(&s), ["Hello"], "{:?}", s.journal);
    }
    // One origin: the keystroke folds as today.
    let mut s = session();
    as_control(&mut s, |s| {
        s.execute("type.create", json!({"x": 10, "y": 50, "text": "", "size": 20, "coalesce": "type-1"})).unwrap();
        let entries = s.journal.len();
        type_folded(s, "type-1", "Hello");
        assert_eq!(s.journal.len(), entries, "folded: {:?}", s.journal);
    });
}
