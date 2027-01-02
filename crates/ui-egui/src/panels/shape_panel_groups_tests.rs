//! #22432: the Shapes panel lists Define Custom Shape results at the top level after the last group, as the Shape
//! picker does (#14296), and a library group that only shares their old group's name keeps its folder.

use craft::ui::runtime::env::Env;
use photocraft_doc::{Path, Subpath};
use photocraft_engine::presets::shapes::{CUSTOM_GROUP, ShapePreset};
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::json;

use super::{PanelInputs, SHAPES, panel_rows, shapes_panel_data};
use crate::panels::preset_panels::PresetUi;

fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    let square = Path::new(vec![Subpath::polygon(&[(20.0, 20.0), (90.0, 20.0), (90.0, 70.0), (20.0, 70.0)])]);
    // A library imported from a file named like the defined shapes' old group.
    let imported = ShapePreset { name: "Imported".into(), path: square.clone(), id: None, defined: false };
    s.presets_mut().shapes.push(Group::new(CUSTOM_GROUP, vec![imported]));
    s.edit("path", |doc, _| {
        doc.work_path = Some(square);
        Ok(())
    })
    .unwrap();
    s.execute("edit.defineCustomShape", json!({"name": "Defined"})).unwrap();
    s
}

#[test]
fn the_defined_shapes_come_from_their_own_list_not_a_panel_folder() {
    let (folders, top, swatches) = shapes_panel_data(&session());
    assert_eq!(
        top.iter().map(|(key, name)| (key.as_str(), name.as_str())).collect::<Vec<_>>(),
        [("Defined", "Defined")],
        "the defined shape alone at the top level"
    );
    let imported = folders.iter().find(|folder| folder.name == CUSTOM_GROUP).expect("the imported group is a folder");
    assert_eq!(imported.items.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["Imported"], "its own shapes only");
    assert!(swatches.iter().any(|swatch| swatch.name == "Defined"), "the defined shape has a thumbnail to draw");
}

#[test]
fn the_rows_end_with_the_defined_shapes_at_the_top_level() {
    let (folders, top, swatches) = shapes_panel_data(&session());
    let inputs = PanelInputs::new(&PresetUi::default(), SHAPES, folders, swatches).top(top);
    let rows = panel_rows(&inputs, &Env::of_root(&egui::Context::default()));
    let at = rows.iter().rposition(|row| row.label == "Defined").expect("the defined shape is listed");
    assert_eq!(rows[at].depth, 0, "at the top level, not in a folder");
    assert_eq!(at, rows.len() - 1, "after the last group");
    let folder = rows.iter().position(|row| row.is_group() && row.label == CUSTOM_GROUP).expect("the imported folder is kept");
    assert_eq!(rows[folder + 1].label, "Imported", "the folder keeps its own shapes");
}
