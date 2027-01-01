//! #26699: `image.variables.dataSets` refuses a name another set has (case-sensitive) and an empty name, leaving the
//! document as it was, and keeps the first 255 characters of a longer name.

use serde_json::{Value, json};

use crate::Session;

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s
}

fn sets(names: &[&str]) -> Value {
    json!({"dataSets": names.iter().map(|name| json!({"name": name})).collect::<Vec<_>>()})
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.variables.data_sets.iter().map(|d| d.name.clone()).collect()
}

/// Runs the command, which must fail with an error holding each of `says` and leave the document and history alone.
fn refused(s: &mut Session, params: Value, says: &[&str]) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute("image.variables.dataSets", params.clone()).expect_err(&params.to_string()).to_string();
    for part in says {
        assert!(error.contains(part), "{params}: `{part}` is missing from: {error}");
    }
    let st = s.active().unwrap();
    assert_eq!(st.doc, before, "{params}");
    assert_eq!(st.history.past_len(), steps, "{params}");
}

#[test]
fn a_name_another_set_has_is_refused_and_names_the_set() {
    let mut s = document();
    s.execute("image.variables.dataSets", sets(&["Data Set 1", "Data Set 2"])).unwrap();
    // The third set of the list repeats the second.
    refused(&mut s, sets(&["Data Set 1", "Data Set 2", "Data Set 2"]), &["\u{201c}Data Set 2\u{201d}", "data set 3", "in use"]);
    // An appended set cannot take a name the document has: it would be the document's third set.
    let mut appended = sets(&["Data Set 1"]);
    appended["append"] = json!(true);
    refused(&mut s, appended, &["\u{201c}Data Set 1\u{201d}", "data set 3", "in use"]);
    assert_eq!(names(&s), ["Data Set 1", "Data Set 2"]);
}

#[test]
fn an_empty_name_is_refused_and_names_the_set() {
    let mut s = document();
    s.execute("image.variables.dataSets", sets(&["Kept"])).unwrap();
    refused(&mut s, sets(&["A", ""]), &["data set 2", "empty"]);
    let mut appended = sets(&[""]);
    appended["append"] = json!(true);
    refused(&mut s, appended, &["data set 2", "empty"]);
    assert_eq!(names(&s), ["Kept"]);
}

#[test]
fn names_that_differ_in_case_or_spaces_and_any_characters_are_kept_as_given() {
    let mut s = document();
    // A name of spaces was not measured: it stays accepted.
    let given = ["Data Set 2", "data set 2", " Data Set 2 ", "1x $%&/ \u{c4}.,;", " "];
    s.execute("image.variables.dataSets", sets(&given)).unwrap();
    assert_eq!(names(&s), given);
    // Appended, the same comparison holds against the document's names.
    let mut appended = sets(&["DATA SET 2", "Data Set 2  "]);
    appended["append"] = json!(true);
    s.execute("image.variables.dataSets", appended).unwrap();
    assert_eq!(names(&s).len(), given.len() + 2);
}

#[test]
fn a_long_name_keeps_its_first_255_characters_not_bytes() {
    let mut s = document();
    // Two-byte and four-byte characters: a cut by bytes or UTF-16 units would keep fewer of them.
    let long: String = "\u{e4}\u{1f600}b".repeat(100);
    let short = "b".repeat(255);
    s.execute("image.variables.dataSets", sets(&[&long, &short])).unwrap();
    let stored = names(&s);
    assert_eq!(stored[0].chars().count(), 255);
    assert!(long.starts_with(&stored[0]), "the kept part is the start of the name");
    assert_eq!(stored[1], short, "a name of 255 characters is kept whole");
}

#[test]
fn names_alike_in_their_first_255_characters_are_in_use() {
    let mut s = document();
    let (one, other) = (format!("{}1", "b".repeat(255)), format!("{}2", "b".repeat(255)));
    refused(&mut s, sets(&[&one, &other]), &["data set 2", "in use"]);
}

/// A document with a piece floating, moved from where it was cut.
fn floating_document() -> Session {
    let mut s = document();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 3, "height": 3})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    s
}

/// The refusal comes after dispatch dropped a floating piece: the piece floats again, with no history step.
#[test]
fn a_refused_name_leaves_a_floating_selection_floating() {
    let mut s = floating_document();
    refused(&mut s, sets(&["Same", "Same"]), &["in use"]);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

/// `image.variables.define` refuses after the same drop, and gives the piece back the same way.
#[test]
fn a_define_refused_for_its_names_leaves_a_floating_selection_floating() {
    let mut s = floating_document();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let (one, other) = (format!("{}1", "b".repeat(255)), format!("{}2", "b".repeat(255)));
    s.execute("image.variables.define", json!({"defs": [], "dataSets": [{"name": one}, {"name": other}]})).unwrap_err();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.doc, before);
    assert_eq!(st.history.past_len(), steps);
}

/// A name longer than a set stores still finds the set, and an imported name is stored cut like any other.
#[test]
fn a_long_name_finds_the_set_stored_under_its_first_255_characters() {
    let mut s = document();
    let long = "\u{e4}b".repeat(150);
    s.execute("image.variables.dataSets", sets(&["Short", &long])).unwrap();
    let applied = s.execute("image.applyDataSet", json!({"name": long})).unwrap();
    assert_eq!(applied["index"], 1, "{applied}");
    let dir = tempfile::tempdir().unwrap();
    let exported = s.execute("file.export.dataSetsAsFiles", json!({"dir": dir.path(), "dataSets": [long], "naming": "{index}"})).unwrap();
    assert_eq!(exported["count"], 1, "{exported}");
    // Appended, the long name is the stored one again.
    let mut appended = sets(&[&long]);
    appended["append"] = json!(true);
    refused(&mut s, appended, &["in use"]);
}

/// A document from before names were cut: a set named by 255 characters and one by those and one more.
fn legacy_document() -> (Session, String, String) {
    let mut s = document();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": layer.0, "type": "textReplacement"}]})).unwrap();
    let short = "b".repeat(255);
    let long = format!("{short}1");
    s.execute("image.variables.dataSets", sets(&[&short, "Other"])).unwrap();
    let stored = long.clone();
    s.edit("legacy name", move |doc, _| {
        doc.variables.data_sets[1].name = stored;
        Ok(())
    })
    .unwrap();
    (s, short, long)
}

/// The whole name wins over its first 255 characters: the export writes the one set asked for.
#[test]
fn an_export_by_a_long_stored_name_leaves_out_the_set_named_by_its_start() {
    let (mut s, short, long) = legacy_document();
    let dir = tempfile::tempdir().unwrap();
    let all = s.execute("file.export.dataSetsAsFiles", json!({"dir": dir.path(), "naming": "all-{index}"})).unwrap();
    let one = s.execute("file.export.dataSetsAsFiles", json!({"dir": dir.path(), "dataSets": [long], "naming": "long-{index}"})).unwrap();
    assert!(one["count"].as_u64() < all["count"].as_u64(), "{one} against {all}");
    let start = s.execute("file.export.dataSetsAsFiles", json!({"dir": dir.path(), "dataSets": [short], "naming": "short-{index}"})).unwrap();
    assert_eq!(start["count"], one["count"], "{start}");
    // Each selector takes the set of its own name, not the other.
    for name in [&long, &short] {
        let plan = super::DataSetExport::plan(&s, &json!({"dir": dir.path(), "dataSets": [name], "naming": "plan-{index}"})).unwrap();
        assert_eq!(plan.sets.iter().map(|set| &set.name).collect::<Vec<_>>(), [name]);
    }
}

/// `image.variables.define` stores a name given twice as before, but not two different names as one.
#[test]
fn define_refuses_names_only_the_cut_makes_equal() {
    let mut s = document();
    s.execute("image.variables.define", json!({"defs": [], "dataSets": [{"name": "Twice"}, {"name": "Twice"}]})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let (one, other) = (format!("{}1", "b".repeat(255)), format!("{}2", "b".repeat(255)));
    let error = s.execute("image.variables.define", json!({"defs": [], "dataSets": [{"name": one}, {"name": other}]})).unwrap_err().to_string();
    assert!(error.contains("data set 2") && error.contains("in use"), "{error}");
    let st = s.active().unwrap();
    assert_eq!(st.doc, before);
    assert_eq!(st.history.past_len(), steps);
    // The same long name twice is a name given twice.
    s.execute("image.variables.define", json!({"defs": [], "dataSets": [{"name": one}, {"name": one}]})).unwrap();
    assert_eq!(names(&s), ["b".repeat(255), "b".repeat(255)]);
}

/// A document from before names were cut that holds only the long name `long`, not its start `short`.
fn only_the_long_name() -> (Session, String, String) {
    let (mut s, short, long) = legacy_document();
    s.edit("only the long name", |doc, _| {
        doc.variables.data_sets.remove(0);
        Ok(())
    })
    .unwrap();
    (s, short, long)
}

/// No two of `stored` are alike once each is cut to the characters a set keeps.
fn none_alike_after_the_cut(stored: &[String]) -> bool {
    let cut: std::collections::HashSet<&str> = stored.iter().map(|name| super::data_set_name(name)).collect();
    cut.len() == stored.len()
}

/// An appended import compares its names with the document's as stored now, which keep 255 characters: the document's
/// long name is taken as its start, so the start is not given to another set. Without that cut of the document's names
/// these appends would store the repeat.
#[test]
fn an_import_does_not_repeat_a_name_by_cutting_it() {
    let params = json!({"useFirstColumnForNames": true, "replace": false});
    // The document's own long name, and then the start of it.
    for appended in [1, 2] {
        let (mut s, short, long) = only_the_long_name();
        let given = if appended == 1 { long } else { short };
        super::import_data_sets_text(&mut s, &format!("Title\n{given}\n"), &params).unwrap();
        let stored = names(&s);
        assert_eq!(stored.len(), 2, "case {appended}");
        assert!(stored[1].starts_with("Data Set "), "case {appended}: {}", stored[1]);
        assert!(none_alike_after_the_cut(&stored), "case {appended}");
    }
    // A document with both sets of the legacy pair: the appended long name still finds no free start.
    let (mut s, _, long) = legacy_document();
    super::import_data_sets_text(&mut s, &format!("Title\n{long}\n"), &params).unwrap();
    let stored = names(&s);
    assert_eq!(stored.len(), 3);
    assert!(stored[2].starts_with("Data Set "), "{}", stored[2]);
}

/// An import never makes two names of the file equal by cutting them: it is refused, with nothing imported. A name
/// given twice is no such case: its later row is numbered, as for any repeated name.
#[test]
fn a_long_import_name_does_not_take_a_short_names_place() {
    let mut s = document();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": layer.0, "type": "textReplacement"}]})).unwrap();
    let short = "b".repeat(255);
    let (one, other) = (format!("{short}1"), format!("{short}2"));
    let params = json!({"useFirstColumnForNames": true});
    let steps = s.active().unwrap().history.past_len();
    for text in [format!("Title\n{one}\n{other}\n"), format!("Title\n{one}\nfine\n{other}\n"), format!("Title\n{one}\n{short}\n")] {
        let error = super::import_data_sets_text(&mut s, &text, &params).unwrap_err().to_string();
        assert!(error.contains("first 255 characters"), "{error}");
        assert!(names(&s).is_empty());
    }
    let problem = super::data_sets_problem(&s, &format!("Title\n{one}\nfine\n{other}\n"), &params);
    assert_eq!(problem, Some(super::ImportProblem::NamesAlike(3)));
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a refused file adds no step");
    super::import_data_sets_text(&mut s, &format!("Title\n{one}\n{one}\nTwice\nTwice\n"), &params).unwrap();
    let stored = names(&s);
    assert_eq!(stored[0], short, "the first of a name keeps it");
    assert_eq!(stored[1], "Data Set 2", "the same name again is numbered");
    assert_eq!(stored[2], "Twice");
    assert_eq!(stored[3], "Data Set 4", "a repeat within the file is numbered");
}

/// An appended name longer than a set keeps, whose first 255 characters are a name the document has, is refused with
/// nothing imported: stored under another name, its selector would apply the document's set. So no long name is ever
/// stored under another name than its own start, and one the document holds whole stays as it was.
#[test]
fn an_appended_long_name_is_kept_whole_beside_the_document_s_start_of_it() {
    let mut s = titled_document();
    let prefix = "b".repeat(255);
    s.execute("image.variables.dataSets", sets(&[&prefix, "Data Set 3"])).unwrap();
    let long = format!("{prefix}x");
    let params = json!({"useFirstColumnForNames": true, "replace": false});
    let steps = s.active().unwrap().history.past_len();
    let text = format!("Title\nfine\n{long}\n");
    let error = super::import_data_sets_text(&mut s, &text, &params).unwrap_err().to_string();
    assert!(error.contains("first 255 characters"), "{error}");
    assert_eq!(super::data_sets_problem(&s, &text, &params), Some(super::ImportProblem::NamesAlike(2)));
    assert_eq!(names(&s), [prefix.as_str(), "Data Set 3"]);
    assert_eq!(s.active().unwrap().history.past_len(), steps, "a refused file adds no step");
    // The document's own name of exactly 255 characters appended again is a repeat and keeps its set.
    super::import_data_sets_text(&mut s, &format!("Title\n{prefix}\n"), &params).unwrap();
    assert_eq!(names(&s).len(), 3);
    // Replacing the document's sets leaves nothing for the long name to be alike to.
    super::import_data_sets_text(&mut s, &text, &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(names(&s), ["fine", prefix.as_str()]);
    // Appended to a set stored under a long name as before names were cut, a different long name is refused as well.
    let (mut s, _, long) = only_the_long_name();
    let other = format!("{}y", super::data_set_name(&long));
    assert!(super::import_data_sets_text(&mut s, &format!("Title\n{other}\n"), &params).is_err());
    assert_eq!(names(&s), [long]);
}

/// The number a set gets for its place is no name the file or the document has.
#[test]
fn an_import_renames_a_cut_name_apart_from_every_other() {
    let mut s = titled_document();
    let prefix = "b".repeat(255);
    // The third row's place would name it "Data Set 3", which the second row has; the fourth row's number is free.
    let text = format!("Title\n{prefix}1\nData Set 3\n\"   \"\n\"   \"\n");
    super::import_data_sets_text(&mut s, &text, &json!({"useFirstColumnForNames": true})).unwrap();
    let stored = names(&s);
    assert_eq!(stored[..2], [&prefix[..], "Data Set 3"]);
    let distinct: std::collections::HashSet<&String> = stored.iter().collect();
    assert_eq!(distinct.len(), 4, "{stored:?}");
}

/// An appended row whose name the document has gets its place's "Data Set N" only when no set has that name.
#[test]
fn an_appended_import_does_not_fall_back_to_a_name_the_document_has() {
    let mut s = document();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": layer.0, "type": "textReplacement"}]})).unwrap();
    let prefix = "b".repeat(255);
    // The appended row is the third set, and the document has a "Data Set 3".
    s.execute("image.variables.dataSets", sets(&[&prefix, "Data Set 3"])).unwrap();
    let params = json!({"useFirstColumnForNames": true, "replace": false});
    super::import_data_sets_text(&mut s, &format!("Title\n{prefix}\nData Set 3\n"), &params).unwrap();
    let stored = names(&s);
    assert_eq!(stored.len(), 4);
    let distinct: std::collections::HashSet<&String> = stored.iter().collect();
    assert_eq!(distinct.len(), 4, "{:?}", &stored[1..]);
}

/// A document with the variable `Title`, for imports that name the sets after their first column.
fn titled_document() -> Session {
    let mut s = document();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": layer.0, "type": "textReplacement"}]})).unwrap();
    s
}

/// The value of `Title` in the set `image.applyDataSet` or the export finds for `name`.
fn applied_title(s: &mut Session, name: &str) -> String {
    let applied = s.execute("image.applyDataSet", json!({"name": name})).unwrap();
    let index = applied["index"].as_u64().unwrap() as usize;
    let set = &s.active().unwrap().doc.variables.data_sets[index];
    match &set.values[0].value {
        photocraft_doc::variables::Value::Text(text) => text.clone(),
        other => panic!("{other:?}"),
    }
}

/// A long name imported alone is stored as its first 255 characters; Apply and the export find that set by the long
/// name. Two names alike in their start are never both imported, so neither selector can land on the other's set.
#[test]
fn each_of_two_long_import_names_alike_in_their_start_finds_its_own_set() {
    let mut s = titled_document();
    let prefix = "b".repeat(255);
    let long = format!("{prefix}1");
    super::import_data_sets_text(&mut s, &format!("Title\n{long}\nother\n"), &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(names(&s), [prefix.as_str(), "other"]);
    assert_eq!(applied_title(&mut s, &long), long);
    let dir = tempfile::tempdir().unwrap();
    let plan = super::DataSetExport::plan(&s, &json!({"dir": dir.path(), "dataSets": [long], "naming": "{index}"})).unwrap();
    assert_eq!(plan.sets.iter().map(|set| set.name.as_str()).collect::<Vec<_>>(), [prefix.as_str()]);
    let other = format!("{prefix}2");
    let error = super::import_data_sets_text(&mut s, &format!("Title\n{long}\n{other}\n"), &json!({"useFirstColumnForNames": true})).unwrap_err();
    assert!(error.to_string().contains("first 255 characters"), "{error}");
}

/// Sets without a name of their own are numbered by their place, but never by a name a set already has: appended to
/// the sets "Other", "Data Set 3" and "Data Set 4", the first of them is the fourth set, whose number is taken.
#[test]
fn a_numbered_name_is_never_one_a_set_already_has() {
    let mut s = titled_document();
    s.execute("image.variables.dataSets", sets(&["Other", "Data Set 3", "Data Set 4"])).unwrap();
    let text = "Title\nx\ny\n";
    super::import_data_sets_text(&mut s, text, &json!({"replace": false})).unwrap();
    let stored = names(&s);
    assert_eq!(stored.len(), 5);
    let distinct: std::collections::HashSet<&String> = stored.iter().collect();
    assert_eq!(distinct.len(), 5, "{stored:?}");
    // A row without a name whose number is a name of the file takes another number: the file's name keeps it.
    super::import_data_sets_text(&mut s, "Title\n\"   \"\nData Set 1\n", &json!({"useFirstColumnForNames": true})).unwrap();
    let stored = names(&s);
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1], "Data Set 1");
    assert_ne!(stored[0], stored[1]);
}

/// A first-column name is a name when it holds more than spaces, also when the spaces fill its first 255 characters.
#[test]
fn an_import_keeps_a_name_whose_first_255_characters_are_spaces() {
    let mut s = document();
    let layer = s.active().unwrap().doc.layers[0].id;
    s.execute("image.variables.define", json!({"defs": [{"name": "Title", "layer": layer.0, "type": "textReplacement"}]})).unwrap();
    let spaces = " ".repeat(255);
    super::import_data_sets_text(&mut s, &format!("Title\n\"{spaces}x\"\n\"   \"\n"), &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(names(&s), [spaces.as_str(), "Data Set 2"]);
}
