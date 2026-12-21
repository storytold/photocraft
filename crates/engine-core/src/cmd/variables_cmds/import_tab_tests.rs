//! #13932: a tab-separated file imports without a `delimiter` parameter.

use super::*;

/// A document with two text variables, `Title` and `Badge`.
fn session_with_variables() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "Title", "layer": layer.0, "type": "textReplacement"},
            {"name": "Badge", "layer": layer.0, "type": "textReplacement"},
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
    import_data_sets_text(&mut s, "Title;Badge\nAlpha;New\n", &json!({})).unwrap();
    // The header is one unknown name, so no value is read from the row.
    assert!(s.active().unwrap().doc.variables.data_sets[0].values.is_empty());
}

#[test]
fn explicit_delimiter_wins_over_detection() {
    let mut s = session_with_variables();
    // The header has a tab, but the caller says comma: the header is one name, "Title\tBadge".
    import_data_sets_text(&mut s, "Title\tBadge,Title\nx,Alpha\n", &json!({"delimiter": ","})).unwrap();
    assert_eq!(sets(&s)[0].1.as_deref(), Some("Alpha"));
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
    import_data_sets_text(&mut s, "\"Title\tA\",Badge\nAlpha,New\n", &json!({})).unwrap();
    let values = &s.active().unwrap().doc.variables.data_sets[0].values;
    assert_eq!(values.len(), 1, "only Badge matches");
    assert_eq!(values[0].variable, "Badge");
}
