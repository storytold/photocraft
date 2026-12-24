//! #13927: Replace Existing Data Sets off appends, and "Data Set N" counts places in the list.

use super::*;
use photocraft_doc::TextLayer;

/// A document with two text variables, `Title` and `Badge`.
fn session_with_variables() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let [title, badge] = ["title", "badge"].map(|name| Layer::new(name, LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() })));
    let (title_id, badge_id) = (title.id, badge.id);
    s.edit("setup", |doc, _| {
        doc.layers.extend([title, badge]);
        Ok(())
    })
    .unwrap();
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "Title", "layer": title_id.0, "type": "textReplacement"},
            {"name": "Badge", "layer": badge_id.0, "type": "textReplacement"},
        ]}),
    )
    .unwrap();
    s
}

/// The data sets as (name, Title value) pairs.
fn sets(s: &Session) -> Vec<(String, Option<String>)> {
    s.active()
        .unwrap()
        .doc
        .variables
        .data_sets
        .iter()
        .map(|d| {
            let title = d.values.iter().find(|v| v.variable == "Title").and_then(|v| match &v.value {
                VarValue::Text(t) => Some(t.clone()),
                _ => None,
            });
            (d.name.clone(), title)
        })
        .collect()
}

const THREE: &str = "Title,Badge\nA,x\nB,y\nC,z\n";

fn names(s: &Session) -> Vec<String> {
    sets(s).into_iter().map(|(n, _)| n).collect()
}

#[test]
fn replace_is_the_default_and_numbers_from_one() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, THREE, &json!({})).unwrap();
    import_data_sets_text(&mut s, THREE, &json!({})).unwrap();
    assert_eq!(names(&s), ["Data Set 1", "Data Set 2", "Data Set 3"]);
}

#[test]
fn appending_keeps_existing_sets_and_continues_the_numbering() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, THREE, &json!({})).unwrap();
    import_data_sets_text(&mut s, THREE, &json!({"replace": false})).unwrap();
    assert_eq!(names(&s), ["Data Set 1", "Data Set 2", "Data Set 3", "Data Set 4", "Data Set 5", "Data Set 6"]);
    import_data_sets_text(&mut s, THREE, &json!({"replace": false})).unwrap();
    assert_eq!(names(&s).len(), 9);
    assert_eq!(names(&s)[8], "Data Set 9");
}

#[test]
fn header_only_file_removes_all_sets_when_replacing_and_changes_nothing_when_appending() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, THREE, &json!({})).unwrap();
    let before = s.active().unwrap().doc.variables.data_sets.clone();
    let states = s.active().unwrap().history.past_len();
    import_data_sets_text(&mut s, "Title,Badge\n", &json!({"replace": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.variables.data_sets, before);
    assert_eq!(s.active().unwrap().history.past_len(), states, "no history state for an import that adds nothing");
    import_data_sets_text(&mut s, "Title,Badge\n", &json!({})).unwrap();
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

#[test]
fn failed_import_keeps_existing_sets_with_either_setting() {
    for replace in [true, false] {
        let mut s = session_with_variables();
        import_data_sets_text(&mut s, THREE, &json!({})).unwrap();
        assert!(import_data_sets_text(&mut s, "", &json!({"replace": replace})).is_err());
        assert!(import_data_sets_text(&mut s, THREE, &json!({"replace": replace, "path": 1, "useFirstColumnForNames": 3})).is_err());
        assert_eq!(names(&s).len(), 3);
    }
}

#[test]
fn wrong_typed_replace_is_an_error_not_a_panic() {
    let mut s = session_with_variables();
    assert!(import_data_sets_text(&mut s, THREE, &json!({"replace": "no"})).is_err());
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

#[test]
fn an_explicit_null_flag_is_an_error_not_the_default() {
    for key in ["replace", "useFirstColumnForNames"] {
        let mut s = session_with_variables();
        let err = import_data_sets_text(&mut s, THREE, &json!({ key: null })).unwrap_err();
        assert!(err.to_string().contains("must be a boolean"), "{key}: {err}");
        assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
    }
}
