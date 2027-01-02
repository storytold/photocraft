//! #14296: the Shape picker lists Define Custom Shape results at the top level, after the last group, and a library
//! group that only shares their old group's name keeps its folder. #30950: a group inside another one stands one step
//! further in, after the shape it was added after.

use photocraft_doc::{Path, Subpath};
use photocraft_engine::presets::shapes::{CUSTOM_GROUP, ShapePreset};
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::json;

use super::shape_picker_data;

fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    let square = Path::new(vec![Subpath::polygon(&[(20.0, 20.0), (90.0, 20.0), (90.0, 70.0), (20.0, 70.0)])]);
    // A library imported from a file named like the defined shapes' old group.
    let imported = ShapePreset { name: "Imported".into(), path: square.clone(), id: None };
    s.presets_mut().shapes.push(Group::new(CUSTOM_GROUP, vec![imported]));
    s.edit("path", |doc, _| {
        doc.work_path = Some(square);
        Ok(())
    })
    .unwrap();
    s.execute("edit.defineCustomShape", json!({"name": "Defined"})).unwrap();
    s
}

/// The picker's rows: how far in, whether it is a group, and the name.
fn rows(s: &photocraft_engine::Session) -> Vec<(usize, bool, String)> {
    shape_picker_data(s).into_iter().map(|row| (row.depth, row.swatch.is_none(), row.name)).collect()
}

#[test]
fn a_library_group_named_like_the_defined_shapes_keeps_its_folder() {
    let rows = rows(&session());
    let library = rows.iter().position(|row| *row == (0, true, CUSTOM_GROUP.into())).expect("the imported group is listed");
    assert_eq!(rows[library + 1..], [(1, false, "Imported".to_string()), (0, false, "Defined".to_string())], "the defined shape stands at the top level");
}

#[test]
fn a_nested_group_stands_further_in_between_the_shapes_of_its_group() {
    let mut s = session();
    let square = s.presets().shapes.last().unwrap().items[0].clone();
    s.presets_mut().shapes = vec![Group::new("Outer", ["One", "Two"].map(|name| ShapePreset { name: name.into(), ..square.clone() }).into())];
    s.execute("shape.presets.edit", json!({"action": "newGroup", "parent": "Outer", "index": 1, "name": "Inner"})).unwrap();
    s.execute("shape.presets.edit", json!({"action": "move", "preset": "Two", "to": "Inner"})).unwrap();
    s.execute("shape.presets.new", json!({"name": "Three", "group": "Outer", "path": "M 0 0 L 9 0 L 9 9 Z"})).unwrap();
    let want = [(0, true, "Outer"), (1, false, "One"), (1, true, "Inner"), (2, false, "Two"), (1, false, "Three"), (0, false, "Defined")];
    assert_eq!(rows(&s), want.map(|(depth, group, name)| (depth, group, name.to_string())));
}
