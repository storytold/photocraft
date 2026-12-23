//! #25801: a new group without a name is "Group N" with N one above the highest layer or group
//! named exactly "Group <number>" anywhere in the document, nested groups included, not the
//! first free number. `layer.new.group` and `layer.new.groupFromLayers` use it; Group Layers
//! (`layer.groupLayers`, not measured) keeps the first free number. The New Group dialog's
//! suggestion is pinned in `crates/ui-egui/src/dialogs/new_group_ui/tests.rs`.

use photocraft_doc::{Document, Layer, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn name_of(s: &Session, r: &Value) -> String {
    let id = LayerId(r["layer"].as_u64().unwrap());
    doc(s).layer(id).unwrap().name.clone()
}

/// A session whose root holds layers or groups named `names` (groups when the name starts with
/// "Group" or "group", pixel layers otherwise).
fn with(names: &[&str]) -> Session {
    let mut s = session();
    for n in names {
        let cmd = if n.to_lowercase().starts_with("group") { "layer.new.group" } else { "layer.new.layer" };
        s.execute(cmd, json!({ "name": n })).unwrap();
    }
    s
}

fn new_group(s: &mut Session, p: Value) -> String {
    let r = s.execute("layer.new.group", p).unwrap();
    name_of(s, &r)
}

#[test]
fn a_new_document_gives_group_1() {
    let mut s = session();
    assert_eq!(new_group(&mut s, json!({})), "Group 1");
}

#[test]
fn the_default_counts_up_from_the_highest_group_n() {
    let cases: [(&[&str], &str); 3] = [(&["Group 3"], "Group 4"), (&["Group 1", "Group 7"], "Group 8"), (&["Group 1", "Group 2"], "Group 3")];
    for (names, expected) in cases {
        let mut s = with(names);
        assert_eq!(new_group(&mut s, json!({})), expected, "{names:?}");
    }
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Group 5"})).unwrap();
    // Layer names count as well as group names.
    assert_eq!(new_group(&mut s, json!({})), "Group 6", "a pixel layer named Group 5");
}

#[test]
fn a_group_nested_in_another_group_counts() {
    let mut s = session();
    s.edit("nest", |d, _| {
        d.layers.push(Layer::group("Group 3", vec![Layer::group("Group 5", vec![])]));
        Ok(())
    })
    .unwrap();
    assert_eq!(new_group(&mut s, json!({})), "Group 6");
}

#[test]
fn names_that_are_not_exactly_group_number_do_not_count() {
    let mut s = with(&["Group 3 copy", "group 4", "Group x", "Group 05", "Group +6", "Group 99999999999999999999999"]);
    assert_eq!(new_group(&mut s, json!({})), "Group 1");
}

#[test]
fn an_undone_group_frees_its_number() {
    let mut s = with(&["Group 4", "Group 5", "Group 6", "Group 7"]);
    assert_eq!(new_group(&mut s, json!({})), "Group 8");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(new_group(&mut s, json!({})), "Group 8");
}

#[test]
fn an_empty_or_blank_name_uses_the_same_number() {
    for name in ["", "   "] {
        let mut s = with(&["Group 3"]);
        assert_eq!(new_group(&mut s, json!({ "name": name })), "Group 4", "{name:?}");
    }
}

#[test]
fn group_from_layers_without_a_name_counts_up() {
    let mut s = with(&["Group 3"]);
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    let r = s.execute("layer.new.groupFromLayers", json!({})).unwrap();
    assert_eq!(name_of(&s, &r), "Group 4");
}

#[test]
fn group_layers_keeps_the_first_free_number() {
    let mut s = with(&["Group 3"]);
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    let r = s.execute("layer.groupLayers", json!({})).unwrap();
    assert_eq!(name_of(&s, &r), "Group 1");
}
