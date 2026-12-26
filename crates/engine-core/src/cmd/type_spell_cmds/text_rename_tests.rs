//! #26495: Check Spelling, Find and Replace Text and glyph insertion rename an auto-named type layer
//! after its new text, as `type.edit` does and as the reference application does after Change and
//! Change All. A name the user gave, and the Type tool's provisional "Layer N", stay.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

fn session_with(texts: &[&str]) -> (Session, Vec<u64>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let ids = texts
        .iter()
        .enumerate()
        .map(|(i, text)| s.execute("type.create", json!({"x": 20, "y": 40 + 50 * i, "text": text, "size": 20})).unwrap()["layer"].as_u64().unwrap())
        .collect();
    (s, ids)
}

fn name(s: &Session, id: u64) -> String {
    s.active().unwrap().doc.layer(LayerId(id)).unwrap().name.clone()
}

/// The text-changing calls under test, each turning "teh cat" (layer `id`) into a text without "teh".
fn edits(id: u64) -> Vec<(&'static str, Value)> {
    vec![
        ("edit.checkSpelling", json!({"action": "change", "layer": id, "start": 0, "end": 3, "word": "teh", "replace": "the"})),
        ("edit.checkSpelling", json!({"action": "changeAll", "layer": id, "word": "teh", "replace": "the"})),
        ("edit.findAndReplaceText", json!({"find": "teh", "replace": "the", "action": "changeAll"})),
        ("type.insertText", json!({"layer": id, "range": [0, 3], "text": "the"})),
    ]
}

#[test]
fn text_changes_rename_an_auto_named_layer_and_keep_it_following() {
    for k in 0..edits(0).len() {
        let (mut s, ids) = session_with(&["teh cat"]);
        let id = ids[0];
        let (cmd, params) = edits(id).swap_remove(k);
        s.execute(cmd, params.clone()).unwrap();
        assert_eq!(name(&s, id), "the cat", "{cmd} {params}: the name follows the new text");
        // Still auto-named: a later text edit renames it too.
        s.execute("type.edit", json!({"layer": id, "text": "brown dog"})).unwrap();
        assert_eq!(name(&s, id), "brown dog", "{cmd} {params}: later edits keep renaming");
        // The rename is part of the edit's undo step.
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(name(&s, id), "teh cat", "{cmd} {params}: undo restores the old name");
    }
}

#[test]
fn find_and_replace_change_renames_the_matched_layer() {
    let (mut s, ids) = session_with(&["red cat"]);
    s.execute("edit.findAndReplaceText", json!({"find": "red", "replace": "blue", "action": "find"})).unwrap();
    let r = s.execute("edit.findAndReplaceText", json!({"find": "red", "replace": "blue", "action": "change"})).unwrap();
    assert!(!r["changed"].is_null(), "{r}");
    assert_eq!(name(&s, ids[0]), "blue cat");
}

#[test]
fn change_all_renames_every_changed_layer_and_only_those() {
    let (mut s, ids) = session_with(&["teh cat", "teh dog", "a bird"]);
    s.execute("edit.findAndReplaceText", json!({"find": "teh", "replace": "the", "action": "changeAll"})).unwrap();
    assert_eq!([name(&s, ids[0]), name(&s, ids[1]), name(&s, ids[2])], ["the cat", "the dog", "a bird"]);
    s.execute("edit.checkSpelling", json!({"action": "changeAll", "word": "bird", "replace": "fish"})).unwrap();
    assert_eq!(name(&s, ids[2]), "a fish");
}

#[test]
fn a_name_the_user_gave_stays_after_every_text_change() {
    for k in 0..edits(0).len() {
        let (mut s, ids) = session_with(&["teh cat"]);
        let id = ids[0];
        s.execute("layer.renameLayer", json!({"layer": id, "name": "Headline"})).unwrap();
        let (cmd, params) = edits(id).swap_remove(k);
        s.execute(cmd, params.clone()).unwrap();
        assert_eq!(name(&s, id), "Headline", "{cmd} {params}");
    }
}

/// A name given at creation that reads like the text ("teh cat" for the text "teh cat") is still the
/// user's: no text change renames it, `type.edit` included.
#[test]
fn a_given_name_equal_to_the_text_stays_after_every_text_change() {
    for k in 0..=edits(0).len() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
        let id = s.execute("type.create", json!({"x": 20, "y": 40, "text": "teh cat", "size": 20, "name": "teh cat"})).unwrap()["layer"].as_u64().unwrap();
        let mut calls = edits(id);
        calls.push(("type.edit", json!({"layer": id, "text": "the cat"})));
        let (cmd, params) = calls.swap_remove(k);
        s.execute(cmd, params.clone()).unwrap();
        assert_eq!(name(&s, id), "teh cat", "{cmd} {params}");
    }
}

#[test]
fn the_type_tools_provisional_name_stays_while_its_text_is_edited() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"x": 20, "y": 40, "text": "teh cat", "size": 20, "name": "Layer 1", "provisionalName": true})).unwrap()["layer"]
        .as_u64()
        .unwrap();
    for (cmd, params) in edits(id) {
        s.execute(cmd, params.clone()).unwrap();
        assert_eq!(name(&s, id), "Layer 1", "{cmd} {params}");
        s.execute("edit.undo", json!({})).unwrap();
    }
}

/// A rename the user undid is no longer theirs: once the text reaches that name and the layer is named after it, the
/// name keeps following later text edits, through `type.edit` and the other text changes alike.
#[test]
fn an_undone_rename_does_not_stop_the_name_following_the_text() {
    for k in 0..=edits(0).len() {
        let (mut s, ids) = session_with(&["teh cat"]);
        let id = ids[0];
        s.execute("layer.renameLayer", json!({"layer": id, "name": "teh dog"})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(name(&s, id), "teh cat");
        s.execute("type.edit", json!({"layer": id, "text": "teh dog"})).unwrap();
        assert_eq!(name(&s, id), "teh dog", "the name follows the text");
        let (cmd, params) = edits(id).into_iter().nth(k).unwrap_or(("type.edit", json!({"layer": id, "text": "the dog"})));
        s.execute(cmd, params.clone()).unwrap();
        assert_eq!(name(&s, id), "the dog", "{cmd} {params}: the name keeps following the text");
    }
}

/// A refused text edit forgets nothing: the undone rename's Redo brings the user's name back, and it stays.
#[test]
fn a_refused_edit_keeps_the_name_a_redo_brings_back() {
    let (mut s, ids) = session_with(&["teh cat"]);
    let id = ids[0];
    s.execute("layer.renameLayer", json!({"layer": id, "name": "teh cat copy"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.execute("type.edit", json!({"layer": id, "kernPair": {"at": 0, "by": 20}})).is_err(), "no pair before the first character");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(name(&s, id), "teh cat copy");
    s.execute("type.edit", json!({"layer": id, "text": "the cat"})).unwrap();
    assert_eq!(name(&s, id), "teh cat copy", "the name the user gave stays");
}
