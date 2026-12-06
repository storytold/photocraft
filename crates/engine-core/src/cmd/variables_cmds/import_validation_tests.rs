//! #13923: a data file that does not fit the document's variables is refused with a message of
//! the matching kind, and the data sets, the active set and the history stay as they were.

use super::*;

/// A document with `Title` (text), `Badge` (visibility) and `Photo` (pixel replacement), and two
/// data sets already in it.
fn session_with_sets() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "Title", "layer": layer.0, "type": "textReplacement"},
            {"name": "Badge", "layer": layer.0, "type": "visibility"},
            {"name": "Photo", "layer": layer.0, "type": "pixelReplacement", "method": "conform"},
        ]}),
    )
    .unwrap();
    import_data_sets_text(&mut s, "Title,Badge,Photo\nKeep A,true,a.png\nKeep B,false,b.png\n", &json!({})).unwrap();
    s
}

/// Everything an import could change: the variables (definitions, sets, active set) and the
/// number of undo steps.
fn state(s: &Session) -> (Variables, usize) {
    let st = s.active().unwrap();
    (st.doc.variables.clone(), st.history.past_len())
}

/// Imports `csv` and expects the refusal of the given kind with nothing changed.
fn refused(csv: &str, params: Value, problem: ImportProblem) {
    let mut s = session_with_sets();
    let before = state(&s);
    let e = import_data_sets_text(&mut s, csv, &params).unwrap_err().to_string();
    assert_eq!(e, format!("{DATA_SET_PARSE_FAILED} {problem}"), "{csv:?}");
    assert!(state(&s) == before, "a refused file changes nothing: {csv:?}");
}

#[test]
fn header_with_too_many_or_too_few_names_is_refused() {
    refused("Title,Badge,Photo,Extra\nx,true,a.png,y\n", json!({}), ImportProblem::TooManyNames);
    refused("Title,Badge\nx,true\n", json!({}), ImportProblem::TooFewNames);
    // A file in another delimiter reads as one name.
    refused("Title;Badge;Photo\nx;true;a.png\n", json!({}), ImportProblem::TooFewNames);
}

#[test]
fn header_name_is_matched_case_sensitively() {
    refused("title,badge,photo\nx,true,a.png\n", json!({}), ImportProblem::UnknownName("title".into()));
}

#[test]
fn a_repeated_header_name_leaves_a_variable_without_a_column() {
    refused("Title,Title,Photo\nx,y,a.png\n", json!({}), ImportProblem::RepeatedName("Title".into()));
}

#[test]
fn short_rows_and_empty_fields_are_incomplete_and_long_rows_have_too_many_values() {
    refused("Title,Badge,Photo\nx,true,a.png\ny,true\n", json!({}), ImportProblem::MissingValue(2));
    refused("Title,Badge,Photo\nx,,a.png\n", json!({}), ImportProblem::MissingValue(1));
    refused("Title,Badge,Photo\nx,true,a.png\ny,true,b.png,z\n", json!({}), ImportProblem::ExtraValues(2));
}

#[test]
fn a_refusal_changes_nothing_when_appending_or_naming_by_first_column() {
    refused("Title,Badge\nx,true\n", json!({"replace": false}), ImportProblem::TooFewNames);
    refused("Title,Badge,Photo\n,true,a.png\n", json!({"useFirstColumnForNames": true}), ImportProblem::MissingValue(1));
}

#[test]
fn valid_files_import_in_any_column_order_with_quotes_and_blank_lines() {
    let mut s = session_with_sets();
    let csv = "Photo,Title,Badge\n\na.png,\"Hello, world\",true\n\nb.png,Plain,false\n";
    assert_eq!(import_data_sets_text(&mut s, csv, &json!({})).unwrap(), json!({"imported": 2}));
    let sets = &s.active().unwrap().doc.variables.data_sets;
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].values.iter().find(|v| v.variable == "Title").unwrap().value, VarValue::Text("Hello, world".into()));
}

#[test]
fn a_header_only_file_imports_no_sets() {
    let mut s = session_with_sets();
    assert_eq!(import_data_sets_text(&mut s, "Title,Badge,Photo\n", &json!({})).unwrap(), json!({"imported": 0}));
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

#[test]
fn a_column_of_set_names_is_not_checked_as_a_variable() {
    // With `useFirstColumnForNames` the first column holds names whatever its header says; without
    // the flag a `DataSet` or empty header labels it, and a name cell may be empty.
    for (csv, params) in [
        ("Label,Title,Badge,Photo\nn1,x,true,a.png\n", json!({"useFirstColumnForNames": true})),
        ("Data Set,Title,Badge,Photo\nn1,x,true,a.png\n", json!({})),
        (",Title,Badge,Photo\n,x,true,a.png\n", json!({})),
    ] {
        let mut s = session_with_sets();
        assert_eq!(import_data_sets_text(&mut s, csv, &params).unwrap(), json!({"imported": 1}), "{csv:?}");
    }
    // Without the flag an unlabelled extra column is still one name too many.
    refused("Label,Title,Badge,Photo\nn1,x,true,a.png\n", json!({}), ImportProblem::TooManyNames);
}

#[test]
fn the_menu_can_ask_what_is_wrong_before_importing() {
    let s = session_with_sets();
    assert_eq!(data_sets_problem(&s, "Title,Badge\nx,true\n", &json!({})), Some(ImportProblem::TooFewNames));
    assert_eq!(data_sets_problem(&s, "Title,Badge,Photo\nx,true,a.png\n", &json!({})), None);
}

#[test]
fn an_empty_or_blank_file_is_refused_with_the_prefixed_message() {
    for csv in ["", "\n\n", " \r\n\t\n"] {
        refused(csv, json!({}), ImportProblem::EmptyFile);
    }
    let s = session_with_sets();
    assert_eq!(data_sets_problem(&s, "\n", &json!({})), Some(ImportProblem::EmptyFile), "the menu can alert on it");
}

#[test]
fn set_names_stay_unique_within_the_file_and_against_the_numbered_fallback() {
    let sets = |s: &Session| s.active().unwrap().doc.variables.data_sets.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    let unique = |names: &[String]| names.iter().enumerate().all(|(i, n)| !names[..i].contains(n));
    let names = json!({"useFirstColumnForNames": true});
    // Two rows naming themselves alike, and a row whose name is taken by a kept set.
    let mut s = session_with_sets();
    import_data_sets_text(
        &mut s,
        "Label,Title,Badge,Photo\ndup,x,true,a.png\ndup,y,true,b.png\nKeep A,z,true,c.png\n",
        &json!({"useFirstColumnForNames": true, "replace": false}),
    )
    .unwrap();
    let all = sets(&s);
    assert_eq!(all.len(), 5);
    assert!(unique(&all), "{all:?}");
    // A numbered fallback that an existing name already holds is not given out twice.
    let mut s = session_with_sets();
    import_data_sets_text(
        &mut s,
        "Label,Title,Badge,Photo\nData Set 2,x,true,a.png\n,y,true,b.png\n",
        &json!({"useFirstColumnForNames": true, "replace": false}),
    )
    .unwrap();
    let all = sets(&s);
    assert!(unique(&all), "{all:?}");
    let mut s = session_with_sets();
    import_data_sets_text(&mut s, "Label,Title,Badge,Photo\nData Set 3,x,true,a.png\n,y,true,b.png\n", &names).unwrap();
    let all = sets(&s);
    assert!(unique(&all), "{all:?}");
}
