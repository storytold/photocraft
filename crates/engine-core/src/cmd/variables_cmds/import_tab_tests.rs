//! #13932: a tab-separated file imports without a `delimiter` parameter.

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

#[test]
fn tab_separated_file_imports_all_values() {
    let mut s = session_with_variables();
    let r = import_data_sets_text(&mut s, "Title\tBadge\nAlpha\tNew\nBeta\tSale\n", &json!({})).unwrap();
    assert_eq!(r["imported"], 2);
    let sets = sets(&s);
    assert_eq!(sets.iter().map(|(_, t)| t.clone().unwrap()).collect::<Vec<_>>(), ["Alpha", "Beta"]);
    assert!(s.active().unwrap().doc.variables.data_sets.iter().all(|d| d.values.len() == 2), "every column filled");
}

#[test]
fn comma_separated_file_still_imports() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Title,Badge\nAlpha,New\n", &json!({})).unwrap();
    assert_eq!(sets(&s)[0].1.as_deref(), Some("Alpha"));
    assert_eq!(s.active().unwrap().doc.variables.data_sets[0].values.len(), 2);
}

#[test]
fn semicolons_are_not_a_delimiter() {
    let mut s = session_with_variables();
    // Read as commas the header is one name, so the file is refused (#13923) and nothing changes.
    let e = import_data_sets_text(&mut s, "Title;Badge\nAlpha;New\n", &json!({})).unwrap_err().to_string();
    assert_eq!(e, format!("{DATA_SET_PARSE_FAILED} {}", ImportProblem::TooFewNames));
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

#[test]
fn explicit_delimiter_wins_over_detection() {
    let mut s = session_with_variables();
    // Detection would read this header as commas (one name, refused); the caller says semicolon.
    assert!(import_data_sets_text(&mut s, "Title;Badge\nAlpha;New\n", &json!({})).is_err());
    import_data_sets_text(&mut s, "Title;Badge\nAlpha;New\n", &json!({"delimiter": ";"})).unwrap();
    assert_eq!(sets(&s)[0].1.as_deref(), Some("Alpha"));
    // The header has a tab, but the caller says comma: tabs are not separators then.
    let e = import_data_sets_text(&mut s, "Title\tBadge\nx\ty\n", &json!({"delimiter": ","})).unwrap_err().to_string();
    assert_eq!(e, format!("{DATA_SET_PARSE_FAILED} {}", ImportProblem::TooFewNames));
}

#[test]
fn quoting_rules_apply_in_tab_separated_files() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Title\tBadge\n\"a\tb \"\"q\"\"\"\tNew\n", &json!({})).unwrap();
    assert_eq!(sets(&s)[0].1.as_deref(), Some("a\tb \"q\""));
}

#[test]
fn tab_inside_a_quoted_header_cell_is_not_a_delimiter() {
    let mut s = session_with_variables();
    // Read with commas, the header names `Title\tA` and `Badge`; the first is no variable. Read with
    // tabs it would be one cell, and the refusal would be another.
    let e = import_data_sets_text(&mut s, "\"Title\tA\",Badge\nAlpha,New\n", &json!({})).unwrap_err().to_string();
    assert_eq!(e, format!("{DATA_SET_PARSE_FAILED} {}", ImportProblem::UnknownName("Title\tA".into())));
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}
