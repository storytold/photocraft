//! #31932: Define Custom Shape's `after` puts the new shape right after another one, in the same group.

use photocraft_doc::{Path, Subpath};
use serde_json::{Value, json};

use crate::Session;
use crate::presets::{PresetsExt, shapes::CUSTOM_GROUP};

/// A document with a triangle as its work path.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    let path = Path::new(vec![Subpath::polygon(&[(20.0, 120.0), (60.0, 40.0), (100.0, 120.0)])]);
    s.edit("path", |doc, _| {
        doc.work_path = Some(path);
        Ok(())
    })
    .unwrap();
    s
}

fn define(s: &mut Session, name: &str, after: Value) -> Value {
    s.execute("edit.defineCustomShape", json!({"name": name, "after": after})).unwrap()
}

/// The shape names of each group, then those outside the groups under "".
fn library(s: &mut Session) -> Vec<(String, Vec<String>)> {
    let list = s.execute("shape.presets.list", json!({})).unwrap();
    let names = |shapes: &Value| shapes.as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let mut all: Vec<_> = list["groups"].as_array().unwrap().iter().map(|g| (g["name"].as_str().unwrap().to_string(), names(&g["shapes"]))).collect();
    all.push((String::new(), names(&list["shapes"])));
    all
}

/// `before` with `name` put into `group` at `at`.
fn with(before: &[(String, Vec<String>)], group: &str, at: usize, name: &str) -> Vec<(String, Vec<String>)> {
    let mut all = before.to_vec();
    all.iter_mut().find(|(g, _)| g == group).unwrap().1.insert(at, name.into());
    all
}

#[test]
fn the_new_shape_is_the_next_one_in_the_same_group() {
    // The first, a middle and the last shape of a group, by name, by group and by position.
    for (after, group, at) in [
        (json!({"preset": "Heart"}), "Symbols", 1),
        (json!({"preset": "Star", "group": "Symbols"}), "Symbols", 2),
        (json!({"preset": "Diamond", "group": "Symbols", "position": 9}), "Symbols", 10),
        (json!({"group": "Arrows", "position": 0}), "Arrows", 1),
    ] {
        let mut s = session();
        let before = library(&mut s);
        let reply = define(&mut s, "Tri", after.clone());
        assert_eq!(reply, json!({"name": "Tri", "count": 1}), "{after}");
        assert_eq!(library(&mut s), with(&before, group, at, "Tri"), "{after}");
    }
}

#[test]
fn a_shape_outside_the_groups_is_followed_directly() {
    let mut s = session();
    for name in ["A", "B"] {
        s.execute("edit.defineCustomShape", json!({"name": name})).unwrap();
    }
    let before = library(&mut s);
    define(&mut s, "C", json!({"preset": "A", "group": CUSTOM_GROUP, "position": 0}));
    assert_eq!(library(&mut s), with(&before, "", 1, "C"));
    let before = library(&mut s);
    define(&mut s, "D", json!({"preset": "B"}));
    assert_eq!(library(&mut s), with(&before, "", 3, "D"));
}

/// No `after`, one that names no shape (a recorded action played on another library) and one of another type.
#[test]
fn without_a_neighbour_the_new_shape_goes_to_the_end() {
    for after in [
        Value::Null,
        json!({}),
        json!("Star"),
        json!({"preset": "Gone"}),
        json!({"preset": "Star", "group": "Arrows"}),
        json!({"preset": "Star", "group": "Symbols", "position": 0}),
        json!({"group": "Symbols", "position": 99}),
    ] {
        let mut s = session();
        s.execute("edit.defineCustomShape", json!({"name": "A"})).unwrap();
        let before = library(&mut s);
        define(&mut s, "Tri", after.clone());
        assert_eq!(library(&mut s), with(&before, "", 1, "Tri"), "{after}");
    }
}

#[test]
fn a_refused_path_or_name_adds_nothing() {
    let mut s = session();
    let before = library(&mut s);
    assert!(s.execute("edit.defineCustomShape", json!({"name": " ", "after": {"preset": "Star"}})).is_err());
    s.edit("path", |doc, _| {
        doc.work_path = Some(Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)])]));
        Ok(())
    })
    .unwrap();
    assert!(s.execute("edit.defineCustomShape", json!({"name": "Line", "after": {"preset": "Star"}})).is_err());
    assert_eq!(library(&mut s), before);
}

/// Two shapes of one name in a group: each is placed, renamed and moved on its own.
#[test]
fn a_taken_name_makes_a_second_shape() {
    let mut s = session();
    let before = library(&mut s);
    define(&mut s, "Star", json!({"preset": "Star"}));
    assert_eq!(library(&mut s), with(&before, "Symbols", 2, "Star"));
    let new = json!({"preset": "Star", "group": "Symbols", "position": 2});
    let shapes = crate::presets::shapes::all_groups(&s);
    assert_eq!((shapes[0].items[1].path.subpaths[0].knots.len(), shapes[0].items[2].path.subpaths[0].knots.len()), (10, 3));
    s.execute("shape.presets.place", new.clone()).unwrap();
    let mut rename = new.clone();
    rename["action"] = json!("rename");
    rename["name"] = json!("Mine");
    s.execute("shape.presets.edit", rename).unwrap();
    assert_eq!(library(&mut s), with(&before, "Symbols", 2, "Mine"));
}

/// The new shape stands in its place after a restart, and settings saved before (no such shape) still load.
#[test]
fn the_place_survives_a_restart() {
    let mut s = session();
    s.execute("edit.defineCustomShape", json!({"name": "A"})).unwrap();
    s.execute("edit.defineCustomShape", json!({"name": "B"})).unwrap();
    let old = s.presets().to_saved_json(&s);
    let before = library(&mut s);
    define(&mut s, "Tri", json!({"preset": "Star"}));
    define(&mut s, "C", json!({"preset": "A"}));
    let after = library(&mut s);
    let new = s.presets().to_saved_json(&s);

    let mut restarted = crate::session();
    restarted.load_saved_presets_json(new);
    assert_eq!(library(&mut restarted), after);
    let mut older = crate::session();
    older.load_saved_presets_json(old);
    assert_eq!(library(&mut older), before);
}

/// The knots of each shape of `name` in the first group (the drawn Star has 10, a defined triangle 3).
fn knots(s: &Session, group: usize, name: &str) -> Vec<usize> {
    s.presets().shapes[group].items.iter().filter(|i| i.name == name).map(|i| i.path.subpaths[0].knots.len()).collect()
}

/// Define Custom Shape keeps the spaces around a name: an edit of "Star " never reaches the drawn "Star" before it.
#[test]
fn a_name_with_spaces_is_edited_on_its_own() {
    for name in ["Star ", " Tri "] {
        for edit in [json!({"action": "delete"}), json!({"action": "rename", "name": "Mine"}), json!({"action": "move", "to": "Arrows"})] {
            let mut s = session();
            define(&mut s, name, json!({"preset": "Star"}));
            let mut params = edit.clone();
            params["preset"] = json!(name);
            s.execute("shape.presets.edit", params).unwrap();
            assert_eq!((knots(&s, 0, "Star"), knots(&s, 0, name)), (vec![10], vec![]), "{name:?} {edit}");
            assert_eq!(knots(&s, 0, "Mine").len(), usize::from(edit["action"] == "rename"));
            assert_eq!(knots(&s, 1, name).len(), usize::from(edit["action"] == "move"));
        }
    }
}

/// A move's position counts as `shape.presets.list` counts: through every group of the name, after the shapes outside
/// the groups in one that is called "Custom Shapes".
#[test]
fn a_move_by_position_takes_that_shape() {
    for (name, outside) in [("Set", 0), (CUSTOM_GROUP, 0), (CUSTOM_GROUP, 2)] {
        let mut s = session();
        s.presets_mut().shapes[0].name = name.into();
        s.presets_mut().shapes[2].name = name.into();
        define(&mut s, "Star", json!({"preset": "Speech Bubble"}));
        for _ in 0..outside {
            s.execute("edit.defineCustomShape", json!({"name": "Star"})).unwrap();
        }
        let first = s.presets().shapes[0].items.len();
        let params = |position: usize| json!({"action": "move", "preset": "Star", "group": name, "position": position, "to": "Nature"});
        if outside > 0 {
            assert!(s.execute("shape.presets.edit", params(1)).is_err(), "a shape outside the groups is not moved");
        }
        s.execute("shape.presets.edit", params(outside + first + 1)).unwrap();
        assert_eq!((knots(&s, 0, "Star"), knots(&s, 2, "Star"), knots(&s, 3, "Star")), (vec![10], vec![], vec![3]), "{name} {outside}");
        assert_eq!(s.edit_state.custom_shapes.len(), outside);
    }
}

/// `position` names the shape by itself; `preset`, when given, must be its name.
#[test]
fn a_move_by_position_needs_no_name() {
    let mut s = session();
    define(&mut s, " Tri ", json!({"preset": "Star"}));
    let at = s.presets().shapes[0].items.iter().position(|shape| shape.name == " Tri ").unwrap();
    let params = json!({"action": "move", "group": "Symbols", "position": at, "to": "Arrows"});
    let mut wrong = params.clone();
    wrong["preset"] = json!("Star");
    assert!(s.execute("shape.presets.edit", wrong).unwrap_err().to_string().contains("no preset \"Star\" at position"));
    let mut past = params.clone();
    past["position"] = json!(999);
    assert!(s.execute("shape.presets.edit", past).unwrap_err().to_string().contains("no preset at position 999"));
    s.execute("shape.presets.edit", params).unwrap();
    assert_eq!((knots(&s, 0, " Tri "), knots(&s, 1, " Tri ")), (vec![], vec![3]));
    // Without a position the name is still needed.
    assert!(s.execute("shape.presets.edit", json!({"action": "move", "group": "Symbols", "to": "Arrows"})).unwrap_err().to_string().contains("preset"));
}

/// Two groups whose names differ in the spaces around them only: the one given is meant, by position and by name.
#[test]
fn a_group_is_looked_up_with_its_spaces() {
    for (action, by_position) in [("move", true), ("move", false), ("delete", true), ("delete", false)] {
        let mut s = session();
        define(&mut s, " Tri ", json!({"preset": "Star"}));
        define(&mut s, " Tri ", json!({"preset": "Arrow Up"}));
        s.presets_mut().shapes[1].name = " Symbols ".into();
        assert_eq!((knots(&s, 0, " Tri "), knots(&s, 1, " Tri ")), (vec![3], vec![3]));
        let mut params = json!({"action": action, "group": " Symbols ", "to": "Nature"});
        if by_position {
            params["position"] = json!(s.presets().shapes[1].items.iter().position(|shape| shape.name == " Tri ").unwrap());
        } else {
            params["preset"] = json!(" Tri ");
        }
        s.execute("shape.presets.edit", params).unwrap();
        assert_eq!((knots(&s, 0, " Tri "), knots(&s, 1, " Tri ")), (vec![3], vec![]), "{action}, by position: {by_position}");
    }
}

/// Only the group really called "Custom Shapes" starts with the shapes outside the groups, not one with spaces around that name.
#[test]
fn a_position_in_a_group_named_almost_like_the_custom_shapes_is_kept() {
    for (name, moved) in [(format!(" {CUSTOM_GROUP} "), 1), (CUSTOM_GROUP.to_string(), 0)] {
        let mut s = session();
        define(&mut s, "Tri", json!({}));
        s.presets_mut().shapes[0].name = name.clone();
        let wanted = s.presets().shapes[0].items[moved].name.clone();
        s.execute("shape.presets.edit", json!({"action": "move", "group": name, "position": 1, "to": "Nature"})).unwrap();
        assert!(s.presets().shapes[0].items.iter().all(|shape| shape.name != wanted), "{name:?}: {wanted} did not move");
    }
}

/// The app saves the presets when the revision of the preferences moves, so an import of shapes alone moves it.
#[test]
fn an_import_of_shapes_alone_is_saved() {
    let mut s = session();
    define(&mut s, "Tri", json!({"preset": "Star"}));
    let mut file = s.execute("edit.presets.exportImportPresets", json!({"action": "export", "kinds": ["customShapes"]})).unwrap();
    // The same shape with one more corner: it replaces the one in the group, and no list gets longer.
    let knots_of_file = file["data"]["customShapes"][0]["path"]["subpaths"][0]["knots"].as_array_mut().unwrap();
    knots_of_file.push(knots_of_file[0].clone());
    let before = s.prefs.rev();
    s.execute("edit.presets.exportImportPresets", json!({"action": "import", "kinds": ["customShapes"], "data": file["data"]})).unwrap();
    assert_eq!(knots(&s, 0, "Tri"), [4]);
    assert!(s.prefs.rev() > before);
}

/// Export Presets writes the shapes the user made, wherever they stand, and importing the file puts each back in its place.
#[test]
fn export_and_import_keep_the_shapes_in_the_groups() {
    let mut s = session();
    define(&mut s, "Star", json!({"preset": "Star"}));
    define(&mut s, "Tri", json!({}));
    let before = library(&mut s);
    let file = s.execute("edit.presets.exportImportPresets", json!({"action": "export", "kinds": ["customShapes"]})).unwrap();
    assert_eq!(file["customShapes"], 2);
    let import = json!({"action": "import", "kinds": ["customShapes"], "data": file["data"]});
    s.execute("edit.presets.exportImportPresets", import.clone()).unwrap();
    assert_eq!((library(&mut s), knots(&s, 0, "Star")), (before, vec![10, 3]));
    let mut other = session();
    let before = library(&mut other);
    other.execute("edit.presets.exportImportPresets", import).unwrap();
    assert_eq!(library(&mut other), with(&with(&before, "", 0, "Tri"), "", 0, "Star"));
}

#[test]
fn shapes_without_a_name_are_numbered_in_the_groups_too() {
    let mut s = session();
    for number in 1..4 {
        let reply = s.execute("edit.defineCustomShape", json!({"after": {"preset": "Star"}})).unwrap();
        assert_eq!(reply, json!({"name": format!("Shape {number}"), "count": number}));
    }
}

/// A name with spaces in one group doesn't hide the trimmed name asked for in another.
#[test]
fn a_name_is_looked_up_in_the_group_given() {
    for edit in [json!({"action": "delete"}), json!({"action": "rename", "name": "Mine"}), json!({"action": "move", "to": "Nature"})] {
        let mut s = session();
        define(&mut s, " Heart ", json!({"preset": "Arrow Left"}));
        let mut params = edit.clone();
        (params["preset"], params["group"]) = (json!(" Heart "), json!("Symbols"));
        s.execute("shape.presets.edit", params).unwrap_or_else(|e| panic!("{edit}: {e}"));
        assert_eq!((knots(&s, 0, "Heart"), knots(&s, 1, " Heart ")), (vec![], vec![3]), "{edit}");
    }
}

/// Only Define Custom Shape makes a shape the user's own, whatever its outline looks like.
#[test]
fn the_outline_does_not_decide_whose_shape_it_is() {
    let export = json!({"action": "export", "kinds": ["customShapes"]});
    let mut s = session();
    let diamond = s.presets().shapes[0].items[9].clone();
    s.edit("path", |doc, _| {
        doc.work_path = Some(diamond.path.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(define(&mut s, "Mine", json!({"preset": "Star"}))["count"], 1);
    let mine = s.presets().shapes[0].items[2].clone();
    assert_eq!((mine.name.as_str(), &mine.path), ("Mine", &diamond.path));

    // A library saved with an older drawing of a built-in shape, and a shape moved to another group.
    s.presets_mut().shapes[0].items[1].path = mine.path;
    s.execute("shape.presets.edit", json!({"action": "move", "preset": "Mine", "to": "Nature"})).unwrap();
    let mut restarted = session();
    restarted.load_saved_presets_json(s.presets().to_saved_json(&s));
    let file = restarted.execute("edit.presets.exportImportPresets", export).unwrap();
    assert_eq!((&file["customShapes"], &file["data"]["customShapes"][0]["name"]), (&json!(1), &json!("Mine")));
}

/// Restore Default Shapes replaces the groups; the shapes the user made go outside them instead of being lost.
#[test]
fn restoring_the_default_shapes_keeps_the_defined_ones() {
    let mut s = session();
    let defaults = library(&mut s);
    define(&mut s, "Outside", json!({}));
    define(&mut s, "Star", json!({"preset": "Star"}));
    define(&mut s, "Tri", json!({"preset": "Arrow Right", "group": "Arrows"}));
    s.execute("shape.presets.edit", json!({"action": "delete", "preset": "Heart"})).unwrap();
    s.execute("shape.presets.reset", json!({})).unwrap();
    let kept = ["Star", "Tri", "Outside"].map(String::from).to_vec();
    let mut all = defaults;
    all.last_mut().unwrap().1 = kept;
    assert_eq!(library(&mut s), all);
    assert_eq!(s.edit_state.custom_shapes[0].path.subpaths[0].knots.len(), 3, "the user's Star, not the built-in one");
    let reply = s.execute("edit.defineCustomShape", json!({})).unwrap();
    assert_eq!(reply, json!({"name": "Shape 4", "count": 4}), "numbered as before the reset");
}
