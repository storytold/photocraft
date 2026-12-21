//! #13928: names from the first column only when asked, and that column still feeds its variable.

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

const NAMED: &str = "Title,Badge\nAlpha,x\nBeta,y\nGamma,z\n";

#[test]
fn flag_off_numbers_the_sets_and_an_empty_header_cell_is_no_name_column() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, NAMED, &json!({})).unwrap();
    let names: Vec<_> = sets(&s).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Data Set 1", "Data Set 2", "Data Set 3"]);

    // A first header cell that is empty or `DataSet` does not turn column 1 into names.
    for header in [",Title,Badge", "DataSet,Title,Badge"] {
        import_data_sets_text(&mut s, &format!("{header}\nn1,Alpha,x\n"), &json!({})).unwrap();
        assert_eq!(sets(&s), [("Data Set 1".to_string(), Some("Alpha".to_string()))], "{header:?}");
    }
}

#[test]
fn flag_on_names_sets_after_the_first_column_which_keeps_its_value() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": true})).unwrap();
    for (name, title) in sets(&s) {
        assert_eq!(Some(name), title);
    }
    assert_eq!(sets(&s).len(), 3);
}

#[test]
fn used_name_falls_back_to_its_position_with_its_values() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": true})).unwrap();
    import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": true, "replace": false})).unwrap();
    let all = sets(&s);
    assert_eq!(all.len(), 6);
    assert_eq!(all[3], ("Data Set 4".to_string(), Some("Alpha".to_string())));
    assert_eq!(all[5], ("Data Set 6".to_string(), Some("Gamma".to_string())));
}

#[test]
fn empty_first_column_value_is_numbered() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Label,Title,Badge\n,Alpha,x\n", &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(sets(&s)[0].0, "Data Set 1");
}

/// The names of the document's data sets.
fn names(s: &Session) -> Vec<String> {
    sets(s).into_iter().map(|(n, _)| n).collect()
}

#[test]
fn a_repeated_first_column_value_does_not_repeat_a_name() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Title,Badge\nAlpha,x\nAlpha,y\nBeta,z\n", &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(names(&s), ["Alpha", "Data Set 2", "Beta"]);
}

#[test]
fn an_empty_cell_after_a_numbered_name_takes_the_next_free_number() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, "Label,Title,Badge\nData Set 2,a,x\n,b,y\n,c,z\n", &json!({"useFirstColumnForNames": true})).unwrap();
    assert_eq!(names(&s), ["Data Set 2", "Data Set 3", "Data Set 4"]);
}

#[test]
fn wrong_typed_flag_is_an_error_not_a_panic() {
    let mut s = session_with_variables();
    assert!(import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": "yes"})).is_err());
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}
