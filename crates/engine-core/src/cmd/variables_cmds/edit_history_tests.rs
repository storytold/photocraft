//! #26723: editing variables is one "Edit Variables" history state that Undo takes back.

use serde_json::{Value, json};

use crate::Session;

/// A document with one layer, and its id.
fn document() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap().0;
    (s, layer)
}

/// Runs `id`, which must add exactly one "Edit Variables" state that Undo and Redo step over.
fn one_step(s: &mut Session, id: &str, params: Value) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute(id, params).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "{id}");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Edit Variables"), "{id}");
    let after = st.doc.clone();
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc, before, "{id}");
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc, after, "{id}");
}

#[test]
fn an_edit_of_variables_or_data_sets_is_one_step_even_without_a_change() {
    let (mut s, layer) = document();
    let set = json!({"name": "Hidden", "values": [{"variable": "show", "kind": "visibility", "value": false}]});
    let both = json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}], "dataSets": [set]});
    one_step(&mut s, "image.variables.define", both.clone());
    let vars = s.active().unwrap().doc.variables.clone();
    assert_eq!((vars.defs.len(), vars.data_sets.len()), (1, 1));
    one_step(&mut s, "image.variables.define", both);
    assert_eq!(s.active().unwrap().doc.variables, vars);
    // An appended set needs a name of its own (#26699).
    let more = json!({"name": "Shown", "values": [{"variable": "show", "kind": "visibility", "value": true}]});
    one_step(&mut s, "image.variables.dataSets", json!({"dataSets": [more], "append": true}));

    // Without `dataSets`, define leaves the sets alone.
    one_step(&mut s, "image.variables.define", json!({"defs": []}));
    let vars = &s.active().unwrap().doc.variables;
    assert_eq!((vars.defs.len(), vars.data_sets.len()), (0, 2));
}

#[test]
fn a_refused_data_set_leaves_the_variables_and_history_alone() {
    let (mut s, layer) = document();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let params = json!({"defs": [{"name": "show", "layer": layer, "type": "visibility"}], "dataSets": [{"values": []}]});
    assert!(s.execute("image.variables.define", params).is_err());
    let st = s.active().unwrap();
    assert_eq!(st.doc, before);
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn values_that_are_no_list_are_refused_and_keep_the_data_sets() {
    let (mut s, _) = document();
    s.execute("image.variables.dataSets", json!({"dataSets": [{"name": "Kept"}]})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let sets = json!([{"name": "Set", "values": "invalid"}]);
    for (id, params) in [("image.variables.define", json!({"defs": [], "dataSets": sets})), ("image.variables.dataSets", json!({"dataSets": sets}))] {
        let error = s.execute(id, params).unwrap_err().to_string();
        assert!(error.contains("`values`"), "{id}: {error}");
        let st = s.active().unwrap();
        assert_eq!((st.doc.variables.data_sets[0].name.as_str(), st.history.past_len()), ("Kept", steps), "{id}");
    }
}
