//! #13928: names from the first column only when asked, and that column still feeds its variable.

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

/// The first column still feeds its variable, so an empty cell there is an empty value, which the import refuses.
#[test]
fn empty_first_column_value_is_refused_as_an_empty_value() {
    let mut s = session_with_variables();
    let err = import_data_sets_text(&mut s, "Title,Badge\n  ,x\n", &json!({"useFirstColumnForNames": true})).unwrap_err().to_string();
    assert_eq!(err, "Could not parse the file contents as a data set. Data set 1 was incomplete.");
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

#[test]
fn wrong_typed_flag_is_an_error_not_a_panic() {
    let mut s = session_with_variables();
    assert!(import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": "yes"})).is_err());
    assert!(s.active().unwrap().doc.variables.data_sets.is_empty());
}

/// No two sets of one import share a name, whatever the first column holds.
fn assert_names_distinct(s: &Session) {
    let names: Vec<_> = sets(s).into_iter().map(|(n, _)| n).collect();
    for (i, n) in names.iter().enumerate() {
        assert!(!names[..i].contains(n), "{n:?} repeats in {names:?}");
    }
}

#[test]
fn numbered_fallback_skips_a_position_name_an_earlier_row_took() {
    let mut s = session_with_variables();
    import_data_sets_text(
        &mut s,
        "DataSet,Title,Badge
Data Set 2,p,x
,p,y
,p,z
",
        &json!({"useFirstColumnForNames": true}),
    )
    .unwrap();
    assert_eq!(sets(&s).len(), 3);
    assert_names_distinct(&s);
}

#[test]
fn repeated_first_column_value_gets_a_distinct_name_and_keeps_its_values() {
    let mut s = session_with_variables();
    import_data_sets_text(
        &mut s,
        "Title,Badge
Alpha,x
Alpha,y
",
        &json!({"useFirstColumnForNames": true}),
    )
    .unwrap();
    let all = sets(&s);
    assert_eq!(all.len(), 2, "nothing is refused");
    assert_names_distinct(&s);
    assert_eq!(all[1].1.as_deref(), Some("Alpha"));
}

#[test]
fn appended_numbered_fallback_avoids_kept_and_file_names() {
    let mut s = session_with_variables();
    import_data_sets_text(&mut s, NAMED, &json!({"useFirstColumnForNames": true})).unwrap();
    import_data_sets_text(
        &mut s,
        "DataSet,Title,Badge
Data Set 5,p,x
,p,y
,p,z
",
        &json!({"useFirstColumnForNames": true, "replace": false}),
    )
    .unwrap();
    assert_eq!(sets(&s).len(), 6);
    assert_names_distinct(&s);
}

#[test]
fn large_import_with_ahead_numbered_collisions_stays_distinct_and_ordered() {
    let mut s = session_with_variables();
    let mut csv = String::from("DataSet,Title,Badge\n");
    for i in 0..500 {
        // Explicit ahead-of-position Data Set names interleaved with blank fallback rows.
        csv.push_str(&format!("Data Set {},p,a\n,p,b\n", i * 2 + 2));
    }
    import_data_sets_text(&mut s, &csv, &json!({"useFirstColumnForNames": true})).unwrap();
    let all = sets(&s);
    assert_eq!(all.len(), 1000);
    let unique: std::collections::HashSet<_> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(unique.len(), all.len(), "every generated and explicit name is distinct");
    assert_eq!(all[0].0, "Data Set 2");
    assert_eq!(all[1].0, "Data Set 3");
    assert_eq!(all[2].0, "Data Set 4");
    assert_eq!(all[3].0, "Data Set 5");
}
