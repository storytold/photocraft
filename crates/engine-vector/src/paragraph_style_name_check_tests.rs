//! A paragraph style takes no empty name and no name of another paragraph style (#29179).

use serde_json::{Value, json};

use super::preview_options;
use crate::Session;

const RENAME: &str = "type.paragraphStyle.rename";
const SET: &str = "type.paragraphStyle.set";

/// A document with a paragraph style for each of `names`, and their ids.
fn session(names: &[&str]) -> (Session, Vec<u64>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    let new = |name| s.execute("type.paragraphStyle.new", json!({"name": name, "fromSelection": false, "attrs": {"size": 20}})).unwrap()["id"].as_u64();
    let ids = names.iter().map(new).map(Option::unwrap).collect();
    (s, ids)
}

/// The document's styles and the number of its history states.
fn state(s: &Session) -> (Value, usize) {
    let st = s.active().unwrap();
    (serde_json::to_value(&st.doc.text_styles).unwrap(), st.history.entries().len())
}

#[test]
fn an_empty_or_used_name_is_refused_and_nothing_changes() {
    let (mut s, ids) = session(&["Body", "Other"]);
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let before = state(&s);
    let refused = |s: &mut Session, command: &str, params: Value, says: &str| {
        let error = s.execute(command, params.clone()).expect_err(command).to_string();
        assert!(error.contains(says), "{command} {params}: {error}");
        assert_eq!(state(s), before, "{command} {params}");
        assert!(photocraft_engine_core::float_cmds::floating(s.active().unwrap()).is_some(), "{command} {params}: a floating selection stays");
    };
    for (name, says) in [("", "empty"), ("   ", "empty"), (" Other ", "Other"), ("Basic Paragraph", "Basic Paragraph")] {
        refused(&mut s, RENAME, json!({"id": ids[0], "name": name}), says);
        refused(&mut s, SET, json!({"id": ids[0], "name": name, "attrs": {"size": 36}, "clear": ["tracking"]}), says);
        let preview = json!({"id": ids[0], "name": name, "attrs": {"size": 36}});
        assert!(preview_options(&s.active().unwrap().doc, &preview, true).is_ok(), "{name:?}: a preview does not fail over a name");
    }
    refused(&mut s, SET, json!({"id": 0, "name": "Other", "attrs": {"size": 36}}), "Other");
    // What else the commands refuse leaves a floating selection alone too.
    refused(&mut s, RENAME, json!({"id": ids[0]}), "missing `name`");
    refused(&mut s, RENAME, json!({"id": 0, "name": "Free"}), "Basic Paragraph");
    refused(&mut s, SET, json!({"id": 999, "name": "Free"}), "999");
}

/// A file can hold a style without a name: that is the name it has.
#[test]
fn a_style_without_a_name_keeps_it() {
    let (mut s, ids) = session(&["Body"]);
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.text_styles.para_style_mut(u32::try_from(ids[0]).unwrap()).unwrap().name.clear();
    s.execute(SET, json!({"id": ids[0], "name": "", "attrs": {"size": 36}})).unwrap();
    let style = state(&s).0["paragraph"][0].clone();
    assert_eq!((&style["name"], &style["char_attrs"]["size_pt"]), (&json!(""), &json!(36.0)));
}

#[test]
fn free_own_shared_and_character_style_names_are_taken() {
    let (mut s, ids) = session(&["Body", "Other"]);
    s.execute("type.characterStyle.new", json!({"name": "Strong", "fromSelection": false})).unwrap();
    let name = |s: &Session, at: usize| state(s).0["paragraph"][at]["name"].clone();
    for command in [RENAME, SET] {
        for (typed, stored) in [("Body", "Body"), (" other ", "other"), ("Strong", "Strong"), ("Body", "Body")] {
            s.execute(command, json!({"id": ids[0], "name": typed})).unwrap();
            assert_eq!(name(&s, 0), stored, "{command}");
        }
    }
    s.execute(SET, json!({"id": 0, "attrs": {"size": 36}})).unwrap();
    s.execute(SET, json!({"id": 0, "name": "Basic Paragraph", "attrs": {"size": 40}})).unwrap();
    assert_eq!(state(&s).0["basic"]["char_attrs"]["size_pt"], 40.0, "Basic Paragraph can still be changed");

    // `new` still gives a used name, so the document holds two styles of one name, as a file can.
    let twin = s.execute("type.paragraphStyle.new", json!({"name": "Other", "fromSelection": false})).unwrap()["id"].clone();
    for (id, at) in [(json!(ids[1]), 1), (twin, 2)] {
        s.execute(SET, json!({"id": id, "name": "Other", "attrs": {"size": 40}})).unwrap();
        s.execute(RENAME, json!({"id": id, "name": "Single"})).unwrap();
        assert_eq!(name(&s, at), "Single");
        assert_eq!(name(&s, 3 - at), "Other");
        assert!(s.execute(RENAME, json!({"id": id, "name": "Other"})).is_err(), "the other one still has the name");
        s.execute("edit.undo", json!({})).unwrap();
    }
}
