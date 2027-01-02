//! #30950: a shape group can stand inside another one, right after a shape, and the shape commands reach into it.

use serde_json::{Value, json};

use super::{ShapePreset, TreeRow, all_groups, tree_rows};
use crate::Session;
use crate::presets::{Group, PresetsExt};

const EDIT: &str = "shape.presets.edit";

fn edit(s: &mut Session, params: Value) -> Value {
    s.execute(EDIT, params).unwrap()
}

/// `Outer` with the shapes One, Inner[Deepest[Three], Two], Four, and the group Last after it.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let path = super::parse("M 0 0 L 90 0 L 90 90 Z").unwrap();
    let shape = |name: &str| ShapePreset { name: name.into(), path: path.clone(), id: None };
    s.presets_mut().shapes = vec![Group::new("Outer", vec![shape("One"), shape("Four")]), Group::new("Last", Vec::new())];
    edit(&mut s, json!({"action": "newGroup", "parent": "Outer", "index": 1, "name": "Inner"}));
    edit(&mut s, json!({"action": "newGroup", "parent": "Inner", "name": "Deepest"}));
    for (name, group) in [("Two", "Inner"), ("Three", "Deepest")] {
        s.execute("shape.presets.new", json!({"name": name, "group": group, "path": "M 0 0 L 90 0 L 90 90 Z"})).unwrap();
    }
    s
}

/// The rows a list shows, a group with a colon, each indented by its depth.
fn shown(s: &Session) -> Vec<String> {
    let groups = all_groups(s);
    let text = |row| match row {
        TreeRow::Group(gi) => format!("{}:", groups[gi].name),
        TreeRow::Shape(gi, ii) => groups[gi].items[ii].name.clone(),
    };
    tree_rows(s).into_iter().map(|(depth, row)| format!("{}{}", " ".repeat(depth), text(row))).collect()
}

#[test]
fn a_new_group_stands_where_it_was_added() {
    let mut s = session();
    assert_eq!(shown(&s), ["Outer:", " One", " Inner:", "  Deepest:", "   Three", "  Two", " Four", "Last:"]);
    // After the same shape: the newer group comes first. Its name is free in the whole library.
    assert_eq!(edit(&mut s, json!({"action": "newGroup", "parent": "Outer", "index": 1, "name": "Last"}))["group"], "Last 1");
    assert_eq!(shown(&s)[..4], ["Outer:", " One", " Last 1:", " Inner:"]);
    // The library keeps the groups in the order they stand in, for lists that do not show the places.
    edit(&mut s, json!({"action": "newGroup", "parent": "Outer", "index": 0, "name": "First"}));
    let order: Vec<_> = s.presets().shapes[0].subgroups.iter().map(|g| g.name.clone()).collect();
    assert_eq!(order, ["First", "Last 1", "Inner"]);
    // Without a parent and a place: the last group at the top level, as before.
    assert_eq!(edit(&mut s, json!({"action": "newGroup"}))["group"], "Group");
    assert_eq!(shown(&s).last().unwrap(), "Group:");
    let before = shown(&s);
    s.execute(EDIT, json!({"action": "newGroup", "parent": "Nowhere"})).unwrap_err();
    assert_eq!(shown(&s), before);
}

#[test]
fn the_list_shows_the_groups_inside_a_group() {
    let mut s = session();
    let list = s.execute("shape.presets.list", json!({})).unwrap();
    let inner = &list["groups"][0]["groups"][0];
    assert_eq!((&inner["name"], &inner["before"], &inner["shapes"][0]["name"]), (&json!("Inner"), &json!(1), &json!("Two")));
    assert_eq!(inner["groups"][0]["shapes"][0]["name"], "Three");
}

#[test]
fn a_shape_in_a_nested_group_is_placed_renamed_moved_and_deleted() {
    let mut s = session();
    let placed = s.execute("shape.presets.place", json!({"preset": "Three", "group": "Deepest", "position": 0})).unwrap();
    assert_eq!(placed["preset"], "Three");
    edit(&mut s, json!({"action": "rename", "preset": "Three", "name": "Renamed"}));
    s.execute(EDIT, json!({"action": "rename", "preset": "One", "name": "Renamed"})).unwrap_err();
    // Into the outer group before its first shape: the inner group keeps its place after One.
    edit(&mut s, json!({"action": "move", "preset": "Renamed", "to": "Outer", "index": 0}));
    assert_eq!(shown(&s), ["Outer:", " Renamed", " One", " Inner:", "  Deepest:", "  Two", " Four", "Last:"]);
    s.execute(EDIT, json!({"action": "delete", "preset": ["Two", "Nowhere"]})).unwrap_err();
    assert_eq!(edit(&mut s, json!({"action": "delete", "preset": ["Two", "Renamed"]}))["deleted"], 2);
    edit(&mut s, json!({"action": "delete", "preset": "One"}));
    let error = s.execute(EDIT, json!({"action": "delete", "preset": "Nowhere"})).unwrap_err().to_string();
    assert!(error.contains("no preset \"Nowhere\""), "{error}");
    assert_eq!(shown(&s), ["Outer:", " Inner:", "  Deepest:", " Four", "Last:"]);
}

#[test]
fn a_nested_group_is_renamed_and_goes_with_the_group_around_it() {
    let mut s = session();
    edit(&mut s, json!({"action": "renameGroup", "group": "Deepest", "name": "Core"}));
    s.execute(EDIT, json!({"action": "renameGroup", "group": "Core", "name": "Last"})).unwrap_err();
    assert_eq!(edit(&mut s, json!({"action": "deleteGroup", "group": "Core"}))["deleted"], 1);
    assert_eq!(shown(&s), ["Outer:", " One", " Inner:", "  Two", " Four", "Last:"]);
    assert_eq!(edit(&mut s, json!({"action": "deleteGroup", "group": "Outer"}))["deleted"], 3);
    assert_eq!(shown(&s), ["Last:"]);
}

/// At the top level a group can stand between the defined custom shapes, and it stays there when one of them goes.
#[test]
fn a_top_level_group_stands_after_the_shape_it_was_added_after() {
    let mut s = session();
    for name in ["First", "Second", "Third"] {
        let path = super::parse("M 0 0 L 90 0 L 90 90 Z").unwrap();
        s.edit_state.custom_shapes.push(crate::edit_menu_cmds::CustomShape { name: name.into(), path });
    }
    edit(&mut s, json!({"action": "newGroup", "index": 2, "name": "Between"}));
    assert_eq!(shown(&s)[8..], ["First", "Second", "Between:", "Third"]);
    // Without a place: after that group too, as it is the last one.
    edit(&mut s, json!({"action": "newGroup", "name": "New"}));
    assert_eq!(shown(&s)[8..], ["First", "Second", "Between:", "New:", "Third"]);
    edit(&mut s, json!({"action": "delete", "preset": "First"}));
    assert_eq!(shown(&s)[8..], ["Second", "Between:", "New:", "Third"]);
}

/// A library group can be named like the group of the defined custom shapes, or like another one with spaces around it.
#[test]
fn a_group_is_found_by_its_exact_name_and_never_among_the_custom_shapes() {
    let mut s = session();
    let path = super::parse("M 0 0 L 90 0 L 90 90 Z").unwrap();
    s.edit_state.custom_shapes.push(crate::edit_menu_cmds::CustomShape { name: "Twin".into(), path: path.clone() });
    let twin = ShapePreset { name: "Twin".into(), path, id: None };
    s.presets_mut().shapes.extend([super::CUSTOM_GROUP, "Set", " Set "].map(|name| Group::new(name, vec![twin.clone()])));
    edit(&mut s, json!({"action": "newGroup", "parent": " Set ", "name": "In"}));
    assert_eq!(s.presets().shapes.last().unwrap().subgroups.len(), 1);
    edit(&mut s, json!({"action": "move", "preset": "Twin", "group": super::CUSTOM_GROUP, "to": "In"}));
    assert_eq!(edit(&mut s, json!({"action": "delete", "preset": ["Twin"], "group": "In"}))["deleted"], 1);
    assert_eq!(s.edit_state.custom_shapes.len(), 1, "the custom shape stays");
    s.execute(EDIT, json!({"action": "renameGroup", "group": " Set ", "name": "Set"})).unwrap_err();
    assert_eq!(edit(&mut s, json!({"action": "move", "preset": " Two ", "to": " Set "}))["group"], " Set ", "the group it went to");
}

/// Migrate Presets adds the groups the library does not have at any level, and a name inside them that is taken gets a number.
#[test]
fn migrated_groups_keep_every_name_to_one_group() {
    let s = session();
    let mut outer = Group::new("Fresh", Vec::new());
    outer.subgroups = ["Inner", "Own"].map(|name| Group::new(name, Vec::new())).into();
    let added = super::new_groups_of(&s.presets().shapes, vec![Group::new("Deepest", Vec::new()), outer]);
    let names: Vec<_> = super::library(&added).iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Fresh", "Inner 1", "Own"]);
}

#[test]
fn a_shape_moved_onto_its_own_place_leaves_the_group_beside_it() {
    let mut s = session();
    let before = shown(&s);
    edit(&mut s, json!({"action": "move", "preset": "One", "to": "Outer", "index": 0}));
    edit(&mut s, json!({"action": "move", "preset": "Four", "to": "Outer"}));
    assert_eq!(shown(&s), before);
}

#[test]
fn saved_presets_keep_the_nested_groups_and_their_places() {
    let s = session();
    let mut reopened = crate::session();
    reopened.load_presets_json(s.presets().to_json(&s));
    assert_eq!(shown(&reopened), shown(&s));
}
