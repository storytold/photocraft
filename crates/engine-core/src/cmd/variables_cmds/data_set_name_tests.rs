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
