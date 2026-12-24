//! #13923: a data file that does not fit the document's variables is refused with a message of
//! the matching kind, and the data sets, the active set and the history stay as they were.

use super::*;
use photocraft_doc::TextLayer;

/// A document with `Title` (text), `Badge` (visibility) and `Photo` (pixel replacement), and two
/// data sets already in it.
fn session_with_sets() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let title = Layer::new("title", LayerContent::Text(TextLayer { text: "Old".into(), ..Default::default() }));
    let photo = Layer::raster("photo", photocraft_color::PixelFormat::RGBA8);
    let (title_id, photo_id) = (title.id, photo.id);
    s.edit("setup", |doc, _| {
        doc.layers.extend([title, photo]);
        Ok(())
    })
    .unwrap();
    s.execute(
        "image.variables.define",
        json!({"defs": [
            {"name": "Title", "layer": title_id.0, "type": "textReplacement"},
            {"name": "Badge", "layer": photo_id.0, "type": "visibility"},
            {"name": "Photo", "layer": photo_id.0, "type": "pixelReplacement", "method": "conform"},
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
fn a_variable_named_twice_in_the_first_line_is_refused() {
    // Three names for three variables, but Photo has no column and Title has two.
    refused(
        "Title,Title,Badge
x,y,true
",
        json!({}),
        ImportProblem::DuplicateName("Title".into()),
    );
    refused(
        "Title,Badge,Badge
x,true,false
",
        json!({"replace": false}),
        ImportProblem::DuplicateName("Badge".into()),
    );
}

#[test]
fn a_row_of_only_delimiters_is_refused_not_skipped() {
    // A tab is whitespace, so a row of tabs reads blank unless the delimiter keeps it.
    refused(
        "Title	Badge	Photo
		
",
        json!({}),
        ImportProblem::MissingValue(1),
    );
    refused(
        "Title,Badge,Photo
,,
",
        json!({}),
        ImportProblem::MissingValue(1),
    );
    // A line with no delimiter and only blanks is still a blank line.
    let mut s = session_with_sets();
    assert_eq!(
        import_data_sets_text(
            &mut s,
            "Title	Badge	Photo
  
",
            &json!({})
        )
        .unwrap(),
        json!({"imported": 0})
    );
}

#[test]
fn header_name_is_matched_case_sensitively() {
    refused("title,badge,photo\nx,true,a.png\n", json!({}), ImportProblem::UnknownName("title".into()));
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
fn every_case_has_its_own_message_and_data_sets_are_numbered_from_the_first_data_row() {
    let mut s = session_with_sets();
    let mut message = |csv: &str| import_data_sets_text(&mut s, csv, &json!({})).unwrap_err().to_string();
    let texts = [
        message("Title,Badge,Photo,Extra\nx,true,a.png,y\n"),
        message("Title,Badge\nx,true\n"),
        message("title,badge,photo\nx,true,a.png\n"),
        message("Title,Badge,Photo\nx,true\n"),
        message("Title,Badge,Photo\nx,true,a.png,z\n"),
    ];
    for (i, a) in texts.iter().enumerate() {
        assert!(a.starts_with(DATA_SET_PARSE_FAILED), "{a}");
        assert!(texts[..i].iter().all(|b| b != a), "two cases share one message: {a}");
    }
    // The header is not counted and blank lines are not data sets: the short one is the third.
    let short = message("Title,Badge,Photo\nx,true,a.png\n\ny,true,b.png\nz,true\n");
    assert!(short.contains('3') && !short.to_lowercase().contains("row"), "{short}");
    // A long row is numbered the same way: the first data set is 1, not 2.
    let long = message("Title,Badge,Photo\nx,true,a.png,q\n");
    assert!(long.contains('1') && !long.contains('2'), "{long}");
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
fn refusal_messages_match_the_reference_wording() {
    let mut s = session_with_sets();
    let mut message = |csv: &str| import_data_sets_text(&mut s, csv, &json!({})).unwrap_err().to_string();
    assert_eq!(
        message("Title,Badge,Photo,Extra\nx,true,a.png,y\n"),
        "Could not parse the file contents as a data set. There were too many variable names in the first line of the text file."
    );
    assert_eq!(
        message("Title,Badge\nx,true\n"),
        "Could not parse the file contents as a data set. There were not enough variable names in the first line of the text file."
    );
    assert_eq!(
        message("Title;Badge;Photo\nx;true;a.png\n"),
        "Could not parse the file contents as a data set. There were not enough variable names in the first line of the text file."
    );
    assert_eq!(
        message("title,badge,photo\nx,true,a.png\n"),
        "Could not parse the file contents as a data set. The name 'title' is not a variable in the current document."
    );
    assert_eq!(message("Title,Badge,Photo\nx,true,a.png\ny,true\n"), "Could not parse the file contents as a data set. Data set 2 was incomplete.");
    assert_eq!(message("Title,Badge,Photo\nx,,a.png\n"), "Could not parse the file contents as a data set. Data set 1 was incomplete.");
    assert_eq!(
        message("Title,Badge,Photo\nx,true,a.png\ny,true,b.png,z\n"),
        "Could not parse the file contents as a data set. Too many values were listed for data set 2."
    );
    assert_eq!(message("\n"), "Could not parse the file contents as a data set. The file is empty: it has no first line of variable names.");
    assert_eq!(message("Title,Title,Badge\nx,y,true\n"), "Could not parse the file contents as a data set. 'Title' appears more than once in the first line.");
}
