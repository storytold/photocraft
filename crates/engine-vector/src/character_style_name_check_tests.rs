//! A character style takes no empty name and no name of another character style (#28056).

use serde_json::{Value, json};

use crate::Session;

const RENAME: &str = "type.characterStyle.rename";
const SET: &str = "type.characterStyle.set";

/// A document with a style of `kind` for each of `names`, and their ids.
fn session(kind: &str, names: &[&str]) -> (Session, Vec<u64>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
    let new = format!("{kind}.new");
    let ids = names.iter().map(|name| s.execute(&new, json!({"name": name, "fromSelection": false, "attrs": {"size": 20}})).unwrap()["id"].as_u64().unwrap());
    let ids = ids.collect();
    (s, ids)
}

/// The document's styles and the number of its history states.
fn state(s: &Session) -> (Value, usize) {
    let st = s.active().unwrap();
    (serde_json::to_value(&st.doc.text_styles).unwrap(), st.history.entries().len())
}

fn name_of(s: &Session, id: u64) -> String {
    s.active().unwrap().doc.text_styles.char_style(u32::try_from(id).unwrap()).unwrap().name.clone()
}

#[test]
fn an_empty_or_used_name_is_refused_and_nothing_changes() {
    let (mut s, ids) = session("type.characterStyle", &["Strong", "Other"]);
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let before = state(&s);
    for (name, says) in [("", "empty"), ("   ", "empty"), ("Other", "Other"), (" Other ", "Other")] {
        for (command, params) in [
            (RENAME, json!({"id": ids[0], "name": name})),
            (SET, json!({"id": ids[0], "name": name})),
            (SET, json!({"id": ids[0], "name": name, "attrs": {"size": 36}, "clear": ["tracking"]})),
        ] {
            let error = s.execute(command, params).expect_err(command).to_string();
            assert!(error.contains(says), "{command} {name:?}: {error}");
            assert_eq!(state(&s), before, "{command} {name:?}");
            assert!(photocraft_engine_core::float_cmds::floating(s.active().unwrap()).is_some(), "{command} {name:?}: a floating selection stays");
        }
    }
    // The commands' other refusals come before the drop too.
    for (command, params, says) in [
        (RENAME, json!({"id": ids[0]}), "missing `name`"),
        (RENAME, json!({"id": 99, "name": "Free"}), "no style with id 99"),
        (SET, json!({"id": 99, "name": "Free"}), "no style with id 99"),
        (SET, json!({"id": ids[0], "attrs": {"align": "center"}}), "no paragraph attributes"),
    ] {
        let error = s.execute(command, params.clone()).expect_err(command).to_string();
        assert!(error.contains(says), "{command} {params}: {error}");
        assert_eq!(state(&s), before, "{command} {params}");
        assert!(photocraft_engine_core::float_cmds::floating(s.active().unwrap()).is_some(), "{command} {params}: a floating selection stays");
    }
}

#[test]
fn a_style_a_file_gave_an_empty_name_can_be_edited_under_it() {
    let mut styles = photocraft_doc::TextStyles::default();
    styles.character.push(photocraft_doc::text_styles::CharacterStyleDef { id: 1, ..Default::default() });
    let edited = super::edited_styles(&styles, &json!({"id": 1, "name": " ", "attrs": {"size": 36}}), false).unwrap();
    assert!(!edited.character[0].attrs.is_empty());
}

#[test]
fn a_free_name_the_own_name_and_no_name_are_taken() {
    let (mut s, ids) = session("type.characterStyle", &["Strong", "Other"]);
    for command in [RENAME, SET] {
        s.execute(command, json!({"id": ids[0], "name": "Strong"})).unwrap();
        assert_eq!(name_of(&s, ids[0]), "Strong", "{command}: the name it has");
        s.execute(command, json!({"id": ids[0], "name": " other "})).unwrap();
        assert_eq!(name_of(&s, ids[0]), "other", "{command}: case tells names apart, spaces around are dropped");
        s.execute(command, json!({"id": ids[0], "name": "Strong"})).unwrap();
    }
    s.execute(SET, json!({"id": ids[0], "attrs": {"size": 36}})).unwrap();
    assert_eq!(name_of(&s, ids[0]), "Strong");
    assert_eq!(state(&s).0["character"][0]["attrs"]["size_pt"], 36.0, "set without a name changes the attributes");
}

#[test]
fn two_styles_of_one_name_can_be_edited_and_renamed() {
    for at in [0, 1] {
        let (mut s, ids) = session("type.characterStyle", &["Twin", "Twin"]);
        s.execute(SET, json!({"id": ids[at], "attrs": {"size": 36}})).unwrap();
        s.execute(SET, json!({"id": ids[at], "name": "Twin", "attrs": {"size": 40}})).unwrap();
        assert_eq!(state(&s).0["character"][at]["attrs"]["size_pt"], 40.0);
        s.execute(RENAME, json!({"id": ids[at], "name": "Single"})).unwrap();
        assert_eq!((name_of(&s, ids[at]), name_of(&s, ids[1 - at])), ("Single".to_owned(), "Twin".to_owned()));
        assert!(s.execute(RENAME, json!({"id": ids[at], "name": "Twin"})).is_err(), "the other one still has the name");
    }
}

#[test]
fn paragraph_styles_behave_as_before() {
    let (mut s, ids) = session("type.paragraphStyle", &["Body", "Other"]);
    let name = |s: &Session| state(s).0["paragraph"][0]["name"].clone();
    s.execute("type.paragraphStyle.set", json!({"id": ids[0], "name": " ", "attrs": {"size": 36}})).unwrap();
    assert_eq!(name(&s), "Body", "set ignores an empty name");
    assert!(s.execute("type.paragraphStyle.rename", json!({"id": ids[0], "name": " "})).is_err());
    for command in ["type.paragraphStyle.rename", "type.paragraphStyle.set"] {
        s.execute("type.paragraphStyle.rename", json!({"id": ids[0], "name": "Body"})).unwrap();
        s.execute(command, json!({"id": ids[0], "name": "Other"})).unwrap();
        assert_eq!(name(&s), "Other", "{command}");
    }
}
