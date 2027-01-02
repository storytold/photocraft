//! #14291: Define Custom Shape keeps a second shape of a taken name, so the Shapes panel and the Shape picker address
//! a custom shape by its `position` in its group: renaming, deleting and placing one of two "TriS" changes or uses
//! only that one. New built-ins must not take over saved names of defined shapes.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use super::CUSTOM_GROUP;
use crate::Session;
use crate::edit_menu_cmds::custom_shapes;
use crate::presets::PresetsExt;

/// Two custom shapes named "TriS": a triangle first, then a square.
fn two_tris() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    for knots in [json!([[10, 10], [90, 10], [50, 80]]), json!([[100, 100], [200, 100], [200, 200], [100, 200]])] {
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        s.execute("edit.defineCustomShape", json!({"name": "TriS"})).unwrap();
    }
    s
}

fn knots(path: &photocraft_doc::Path) -> usize {
    path.subpaths.iter().map(|sp| sp.knots.len()).sum()
}

/// The custom shapes as (name, knots).
fn library(s: &Session) -> Vec<(String, usize)> {
    custom_shapes(s).iter().map(|c| (c.name.clone(), knots(&c.path))).collect()
}

/// The knots of the shape layer `shape.presets.place` made.
fn placed_knots(s: &mut Session, p: Value) -> usize {
    let r = s.execute("shape.presets.place", p).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => knots(&sh.path),
        other => panic!("not a shape layer: {other:?}"),
    }
}

fn edit(s: &mut Session, p: Value) -> crate::Result<Value> {
    s.execute("shape.presets.edit", p)
}

#[test]
fn placing_by_position_uses_the_chosen_shape() {
    let mut s = two_tris();
    assert_eq!(placed_knots(&mut s, json!({"preset": "TriS", "group": CUSTOM_GROUP, "position": 1})), 4, "the second TriS, the square");
    assert_eq!(placed_knots(&mut s, json!({"preset": "TriS", "group": CUSTOM_GROUP, "position": 0})), 3);
    assert_eq!(placed_knots(&mut s, json!({"group": CUSTOM_GROUP, "position": 1})), 4, "the position alone is enough");
    assert_eq!(placed_knots(&mut s, json!({"preset": "TriS"})), 3, "a name alone is the first of that name");
}

#[test]
fn renaming_by_position_renames_only_the_chosen_shape() {
    let mut s = two_tris();
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "position": 1, "name": "Square"})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 3), ("Square".to_string(), 4)]);
}

#[test]
fn deleting_by_position_deletes_only_the_chosen_shape() {
    let mut s = two_tris();
    edit(&mut s, json!({"action": "delete", "preset": "TriS", "group": CUSTOM_GROUP, "position": 1})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 3)]);
    let mut s = two_tris();
    edit(&mut s, json!({"action": "delete", "group": CUSTOM_GROUP, "position": 0})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 4)]);
}

#[test]
fn a_name_alone_renames_and_deletes_the_first_of_that_name() {
    let mut s = two_tris();
    edit(&mut s, json!({"action": "delete", "preset": "TriS"})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 4)], "one shape is deleted, not every TriS");
    let mut s = two_tris();
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "name": "First"})).unwrap();
    assert_eq!(library(&s), [("First".to_string(), 3), ("TriS".to_string(), 4)]);
}

#[test]
fn a_bad_position_is_an_error_that_changes_nothing() {
    let mut s = two_tris();
    let bad = [
        json!({"position": 1}),
        json!({"group": CUSTOM_GROUP, "position": 2}),
        json!({"group": CUSTOM_GROUP, "position": -1}),
        json!({"group": CUSTOM_GROUP, "position": 0.5}),
        json!({"group": CUSTOM_GROUP, "position": "1"}),
        json!({"group": "No Such Group", "position": 0}),
        json!({"preset": "Other", "group": CUSTOM_GROUP, "position": 1}),
    ];
    for p in bad {
        let mut place = p.clone();
        place["rect"] = json!([0, 0, 50, 50]);
        assert!(s.execute("shape.presets.place", place).is_err(), "place {p}");
        let mut rename = p.clone();
        rename["action"] = json!("rename");
        rename["name"] = json!("X");
        assert!(edit(&mut s, rename).is_err(), "rename {p}");
        let mut delete = p.clone();
        delete["action"] = json!("delete");
        assert!(edit(&mut s, delete).is_err(), "delete {p}");
    }
    assert_eq!(library(&s), [("TriS".to_string(), 3), ("TriS".to_string(), 4)]);
    assert_eq!(s.active().unwrap().doc.walk().len(), 1, "no shape layer was placed");
}

/// Two custom shapes named "  RectA  " (Define Custom Shape keeps the spaces): the position and the exact name pick
/// the second, and the name alone the first.
#[test]
fn a_name_with_spaces_is_matched_as_it_is() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    for knots in [json!([[10, 10], [90, 10], [50, 80]]), json!([[100, 100], [200, 100], [200, 200], [100, 200]])] {
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        s.execute("edit.defineCustomShape", json!({"name": "  RectA  "})).unwrap();
    }
    assert_eq!(placed_knots(&mut s, json!({"preset": "  RectA  ", "group": CUSTOM_GROUP, "position": 1})), 4);
    assert_eq!(placed_knots(&mut s, json!({"preset": "  RectA  "})), 3);
    assert!(s.execute("shape.presets.place", json!({"preset": " Heart "})).is_ok(), "a padded name still finds a preset");
    edit(&mut s, json!({"action": "rename", "preset": "  RectA  ", "group": CUSTOM_GROUP, "position": 1, "name": "Square"})).unwrap();
    assert_eq!(library(&s), [("  RectA  ".to_string(), 3), ("Square".to_string(), 4)]);
    edit(&mut s, json!({"action": "delete", "preset": "  RectA  "})).unwrap();
    assert_eq!(library(&s), [("Square".to_string(), 4)]);
}

/// A custom shape named like a built-in one ("Heart"): naming the Custom Shapes group renames or deletes the custom
/// one, and the built-in stays.
#[test]
fn the_custom_group_reaches_a_custom_shape_named_like_a_built_in_one() {
    let mut s = two_tris();
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "position": 0, "name": "Heart"})).unwrap();
    let built_in = |s: &Session| s.presets().shapes.iter().flat_map(|g| &g.items).filter(|i| i.name == "Heart").count();
    let before = built_in(&s);
    assert!(before > 0, "a built-in Heart");
    edit(&mut s, json!({"action": "rename", "preset": "Heart", "group": CUSTOM_GROUP, "name": "Mine"})).unwrap();
    assert_eq!(library(&s), [("Mine".to_string(), 3), ("TriS".to_string(), 4)]);
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "name": "Heart"})).unwrap();
    edit(&mut s, json!({"action": "delete", "preset": "Heart", "group": CUSTOM_GROUP})).unwrap();
    assert_eq!(library(&s), [("Mine".to_string(), 3)]);
    assert_eq!(built_in(&s), before, "the built-in Heart is untouched");
}

/// The group and position of the first library (not custom) shape named `name`.
fn library_at(s: &Session, name: &str) -> (String, usize) {
    s.presets().shapes.iter().find_map(|g| Some((g.name.clone(), g.items.iter().position(|i| i.name == name)?))).unwrap()
}

/// How many library (not custom) shapes are named `name`.
fn library_count(s: &Session, name: &str) -> usize {
    s.presets().shapes.iter().flat_map(|g| &g.items).filter(|i| i.name == name).count()
}

#[test]
fn saved_shape_names_survive_the_expanded_library() {
    let mut s = two_tris();
    for name in ["Home", "Heart"] {
        edit(&mut s, json!({"action": "rename", "preset": "TriS", "name": name})).unwrap();
    }
    let (group, position) = library_at(&s, "Home");
    let house = placed_knots(&mut s, json!({"preset":"Home", "group":group, "position":position}));
    assert_ne!(house, 3);
    assert_eq!(placed_knots(&mut s, json!({"preset":"Home", "group":group})), house);
    assert_eq!(placed_knots(&mut s, json!({"preset":"Home"})), 3);
    assert_eq!(knots(&super::selected_preset(&s, "Home", None, None).unwrap().path), 3);
    assert_eq!(knots(&super::filter_path(&s, &json!({"shapeName":"Home"})).unwrap()), 3);
    assert_eq!(super::selected_preset(&s, "Heart", None, None).unwrap(), s.presets().shapes[0].items[0]);
    edit(&mut s, json!({"action":"rename", "preset":"Home", "name":"Pencil"})).unwrap();
    assert_eq!(library(&s)[0], ("Pencil".to_string(), 3));
    edit(&mut s, json!({"action":"delete", "preset":"Pencil"})).unwrap();
    assert_eq!(library(&s), [("Heart".to_string(), 4)]);
    assert_eq!(library_count(&s, "Pencil"), 1);
    assert_eq!(placed_knots(&mut s, json!({"preset":"Home"})), house);
}

/// With a custom "Heart", the Shapes panel keys the built-in Heart by its group and position too, so a `position`
/// renames or deletes a library shape as well as a custom one; the custom Heart stays.
#[test]
fn a_position_renames_and_deletes_a_library_shape() {
    let mut s = two_tris();
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "position": 0, "name": "Heart"})).unwrap();
    let (group, at) = library_at(&s, "Heart");
    edit(&mut s, json!({"action": "rename", "preset": "Heart", "group": group, "position": at, "name": "Love"})).unwrap();
    assert_eq!(library_at(&s, "Love"), (group.clone(), at), "the built-in Heart is renamed in place");
    assert_eq!(library_count(&s, "Heart"), 0);
    assert_eq!(library(&s), [("Heart".to_string(), 3), ("TriS".to_string(), 4)], "the custom Heart stays");
    // A taken name is refused, as a rename by name is.
    assert!(edit(&mut s, json!({"action": "rename", "preset": "Love", "group": group, "position": at, "name": "Star"})).is_err());
    assert!(edit(&mut s, json!({"action": "delete", "preset": "Heart", "group": group, "position": at})).is_err(), "a stale name is refused");
    edit(&mut s, json!({"action": "delete", "preset": "Love", "group": group, "position": at})).unwrap();
    assert_eq!(library_count(&s, "Love"), 0, "the built-in is deleted");
    assert_eq!(library(&s), [("Heart".to_string(), 3), ("TriS".to_string(), 4)], "the custom Heart stays");
}

/// Restoring the default shapes with `append` adds a second built-in "Heart" in another group: a position deletes the
/// one in that group and keeps the other.
#[test]
fn a_position_picks_one_of_two_library_shapes_of_one_name() {
    let mut s = crate::session();
    s.execute("shape.presets.reset", json!({"append": true})).unwrap();
    assert_eq!(library_count(&s, "Heart"), 2);
    let (first, at) = library_at(&s, "Heart");
    let second = s.presets().shapes.iter().rev().find(|g| g.items.iter().any(|i| i.name == "Heart")).unwrap().name.clone();
    assert_ne!(first, second);
    edit(&mut s, json!({"action": "delete", "preset": "Heart", "group": second, "position": at})).unwrap();
    assert_eq!(library_count(&s, "Heart"), 1);
    assert_eq!(library_at(&s, "Heart"), (first, at), "the first Heart stays");
}

/// A library group may be named "Custom Shapes", as on main: a new preset, a new group, a renamed group and a move
/// can take that name. A position in that group counts the defined custom shapes first and the library group's shapes
/// after them, so both stay reachable and the custom shapes keep their positions.
#[test]
fn a_library_group_may_take_the_custom_group_name() {
    let path = "M 0 0 L 10 0 L 10 10 Z";
    let mut s = two_tris();
    edit(&mut s, json!({"action": "newGroup", "name": CUSTOM_GROUP})).unwrap();
    assert!(s.presets().shapes.iter().any(|g| g.name == CUSTOM_GROUP), "a new group of that name");
    let mut s = two_tris();
    edit(&mut s, json!({"action": "renameGroup", "group": "Symbols", "name": CUSTOM_GROUP})).unwrap();
    assert!(s.presets().shapes.iter().all(|g| g.name != "Symbols"), "a group renamed to it");
    let mut s = two_tris();
    s.execute("shape.presets.new", json!({"name": "Sq", "group": CUSTOM_GROUP, "path": path})).unwrap();
    assert_eq!(library_at(&s, "Sq").0, CUSTOM_GROUP, "a new preset in that group");
    edit(&mut s, json!({"action": "move", "preset": "Star", "to": CUSTOM_GROUP})).unwrap();
    assert_eq!(library_at(&s, "Star").0, CUSTOM_GROUP, "a move into it");
    // The custom shapes are positions 0 and 1, the library group's "Sq" and "Star" 2 and 3.
    assert_eq!(placed_knots(&mut s, json!({"group": CUSTOM_GROUP, "position": 1})), 4, "the custom square");
    assert_eq!(placed_knots(&mut s, json!({"preset": "Sq", "group": CUSTOM_GROUP, "position": 2})), 3, "the library's Sq");
    edit(&mut s, json!({"action": "delete", "preset": "Star", "group": CUSTOM_GROUP, "position": 3})).unwrap();
    assert_eq!(library_count(&s, "Star"), 0, "the library's Star is deleted");
    edit(&mut s, json!({"action": "delete", "preset": "TriS", "group": CUSTOM_GROUP, "position": 0})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 4)], "the custom triangle is deleted, the square stays");
    assert_eq!(library_at(&s, "Sq").0, CUSTOM_GROUP, "the library's Sq stays");
}

/// A library group named "Custom Shapes" (saved, imported or migrated) keeps its name when presets load, and does not
/// take the custom shapes' place: that group name still renames and deletes the custom shapes first, and the library
/// group's shapes are reached at the positions after them.
#[test]
fn a_saved_library_group_named_custom_shapes_does_not_hide_the_custom_shapes() {
    let mut s = two_tris();
    let shape = super::all_groups(&s).pop().unwrap().items.swap_remove(0);
    let saved = json!({"shapes": [super::Group::<super::ShapePreset>::new("Symbols", vec![]), super::Group::new(CUSTOM_GROUP, vec![shape])]});
    s.load_presets_json(saved);
    let names: Vec<String> = s.presets().shapes.iter().map(|g| g.name.clone()).collect();
    assert_eq!(names, ["Symbols", CUSTOM_GROUP], "the saved group keeps its name");
    edit(&mut s, json!({"action": "delete", "preset": "TriS", "group": CUSTOM_GROUP, "position": 0})).unwrap();
    assert_eq!(library(&s), [("TriS".to_string(), 4)], "the custom triangle is deleted");
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "name": "Square"})).unwrap();
    assert_eq!(library(&s), [("Square".to_string(), 4)], "the custom square is renamed");
    let saved = s.presets().shapes.iter().find(|g| g.name == CUSTOM_GROUP).unwrap();
    assert_eq!(saved.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["TriS"], "the saved group is untouched");
    edit(&mut s, json!({"action": "rename", "preset": "TriS", "group": CUSTOM_GROUP, "position": 1, "name": "Saved"})).unwrap();
    assert_eq!(s.presets().shapes[1].items[0].name, "Saved", "position 1 is the saved group's shape");
    assert_eq!(library(&s), [("Square".to_string(), 4)], "the custom square stays");
}

/// A name with `"group": "Custom Shapes"` matches as given in every group of that name before it matches trimmed: a
/// library shape named " TriS " in a library group of that name comes before the custom "TriS".
#[test]
fn a_padded_name_in_a_library_group_of_the_custom_name_is_matched_as_given() {
    let mut s = two_tris();
    // `shape.presets.new` trims a name, so the padded one comes from a saved or imported library: the square.
    let mut padded = super::all_groups(&s).pop().unwrap().items.swap_remove(1);
    padded.name = " TriS ".into();
    s.presets_mut().shapes.push(super::Group::new(CUSTOM_GROUP, vec![padded]));
    assert_eq!(placed_knots(&mut s, json!({"preset": " TriS ", "group": CUSTOM_GROUP})), 4, "the library's padded square");
    assert_eq!(placed_knots(&mut s, json!({"preset": "TriS", "group": CUSTOM_GROUP})), 3, "the custom triangle");
}

/// Two library groups `Set` and ` Set ` (a saved or migrated library keeps a padded group name), each with a "Badge" at
/// position 0: a positional reference to ` Set ` places, renames and deletes the Badge of ` Set `, not the one of `Set`.
#[test]
fn a_position_in_a_padded_group_name_counts_in_that_group() {
    let two_sets = || {
        let mut s = two_tris();
        let mut shapes = super::all_groups(&s).pop().unwrap().items;
        let (mut square, mut triangle) = (shapes.swap_remove(1), shapes.swap_remove(0));
        (triangle.name, square.name) = ("Badge".into(), "Badge".into());
        s.presets_mut().shapes.push(super::Group::new("Set", vec![triangle]));
        s.presets_mut().shapes.push(super::Group::new(" Set ", vec![square]));
        s
    };
    let badges = |s: &Session| -> Vec<(String, usize)> {
        s.presets()
            .shapes
            .iter()
            .flat_map(|g| g.items.iter().filter(|i| i.name == "Badge" || i.name == "Mine").map(|i| (g.name.clone(), knots(&i.path))))
            .collect()
    };
    let mut s = two_sets();
    assert_eq!(placed_knots(&mut s, json!({"preset": "Badge", "group": " Set ", "position": 0})), 4, "the square of \" Set \"");
    assert_eq!(placed_knots(&mut s, json!({"preset": "Badge", "group": "Set", "position": 0})), 3, "the triangle of \"Set\"");
    edit(&mut s, json!({"action": "delete", "preset": "Badge", "group": " Set ", "position": 0})).unwrap();
    assert_eq!(badges(&s), [("Set".to_string(), 3)], "only the Badge of \" Set \" is deleted");
    let mut s = two_sets();
    edit(&mut s, json!({"action": "rename", "preset": "Badge", "group": " Set ", "position": 0, "name": "Mine"})).unwrap();
    assert_eq!(badges(&s), [("Set".to_string(), 3), (" Set ".to_string(), 4)]);
    assert_eq!(s.presets().shapes.iter().find(|g| g.name == " Set ").unwrap().items[0].name, "Mine");
    // A padded group name no group has still finds the group of the trimmed name.
    let mut s = two_sets();
    assert_eq!(placed_knots(&mut s, json!({"preset": "Badge", "group": "  Set", "position": 0})), 3, "the trimmed fallback");
    // Without a position too: a rename or delete by name in ` Set ` changes that group's Badge.
    let mut s = two_sets();
    edit(&mut s, json!({"action": "delete", "preset": "Badge", "group": " Set "})).unwrap();
    assert_eq!(badges(&s), [("Set".to_string(), 3)], "the name alone deletes the Badge of \" Set \"");
    let mut s = two_sets();
    edit(&mut s, json!({"action": "rename", "preset": "Badge", "group": " Set ", "name": "Mine"})).unwrap();
    assert_eq!(s.presets().shapes.iter().find(|g| g.name == " Set ").unwrap().items[0].name, "Mine", "the name alone renames it");
}

/// Without defined custom shapes, two library groups named "Custom Shapes" count in list order: position 0 is the
/// first group's shape, as the params doc says, and [`super::shape_position`] gives the positions back.
#[test]
fn library_groups_of_the_custom_name_count_in_order_without_defined_shapes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let shape = |name: &str, path: &str| super::ShapePreset { name: name.into(), path: super::parse(path).unwrap(), id: None };
    s.presets_mut().shapes.push(super::Group::new(CUSTOM_GROUP, vec![shape("A", "M 0 0 L 10 0 L 10 10 Z")]));
    s.presets_mut().shapes.push(super::Group::new(CUSTOM_GROUP, vec![shape("B", "M 0 0 L 10 0 L 10 10 L 0 10 Z")]));
    assert!(custom_shapes(&s).is_empty());
    let groups = super::all_groups(&s);
    let first = groups.iter().position(|g| g.name == CUSTOM_GROUP).unwrap();
    let has_custom = super::has_custom_shapes(&s);
    assert_eq!(super::shape_at_position(&groups, CUSTOM_GROUP, 0, has_custom), Some((first, 0)), "position 0 is A");
    assert_eq!(super::shape_at_position(&groups, CUSTOM_GROUP, 1, has_custom), Some((first + 1, 0)), "position 1 is B");
    for position in 0..2 {
        let (gi, ii) = super::shape_at_position(&groups, CUSTOM_GROUP, position, has_custom).unwrap();
        assert_eq!(super::shape_position(&groups, gi, ii, has_custom), Some(position), "round trip of {position}");
    }
    assert_eq!(placed_knots(&mut s, json!({"preset": "A", "group": CUSTOM_GROUP, "position": 0})), 3, "the command agrees");
    edit(&mut s, json!({"action": "rename", "preset": "B", "group": CUSTOM_GROUP, "position": 1, "name": "C"})).unwrap();
    assert_eq!(s.presets().shapes[first + 1].items[0].name, "C");
}

/// A rename or delete by name addressed to a padded group (` Set `) that does not have the shape is refused, even when
/// the group of the trimmed name (`Set`) has it: the shape there is left alone.
#[test]
fn a_padded_group_without_the_shape_refuses_a_rename_or_delete_by_name() {
    let mut s = two_tris();
    let mut shapes = super::all_groups(&s).pop().unwrap().items;
    let (mut y, mut x) = (shapes.swap_remove(1), shapes.swap_remove(0));
    (x.name, y.name) = ("X".into(), "Y".into());
    s.presets_mut().shapes.push(super::Group::new("Set", vec![x]));
    s.presets_mut().shapes.push(super::Group::new(" Set ", vec![y]));
    let before = s.presets().shapes.clone();
    assert!(edit(&mut s, json!({"action": "rename", "preset": "X", "group": " Set ", "name": "Z"})).is_err(), "rename is refused");
    assert!(edit(&mut s, json!({"action": "delete", "preset": "X", "group": " Set "})).is_err(), "delete is refused");
    assert_eq!(s.presets().shapes, before, "X in \"Set\" is unchanged");
}

/// A list of names to delete from a padded group (` Set ` next to `Set`) deletes from that group, not the trimmed one.
#[test]
fn a_list_of_names_deletes_from_the_padded_group() {
    let mut s = two_tris();
    let shapes = super::all_groups(&s).pop().unwrap().items;
    let tri = shapes[0].clone();
    s.presets_mut().shapes.push(super::Group::new("Set", vec![tri.clone()]));
    s.presets_mut().shapes.push(super::Group::new(" Set ", vec![tri]));
    let (set, padded) = (s.presets().shapes.len() - 2, s.presets().shapes.len() - 1);
    edit(&mut s, json!({"action": "delete", "preset": ["TriS"], "group": " Set "})).unwrap();
    assert_eq!(s.presets().shapes[set].items.len(), 1, "\"Set\" is unchanged");
    assert!(s.presets().shapes[padded].items.is_empty(), "\" Set \" lost the shape");
    assert!(edit(&mut s, json!({"action": "delete", "preset": ["TriS"], "group": " Set "})).is_err(), "no shape left there");
    assert_eq!(s.presets().shapes[set].items.len(), 1);
}
