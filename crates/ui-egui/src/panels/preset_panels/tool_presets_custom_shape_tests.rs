//! #31830: a Custom Shape tool preset stores the tool's shape and gives it back, for the picker and for the next drag.

use photocraft_doc::vector::{Path, Subpath};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{new_params, select};
use crate::PhotocraftApp;
use crate::panels::preset_browser::chosen_shape;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CustomShape;
    app
}

/// The + button's preset of the current Custom Shape settings; its name.
fn save(app: &mut PhotocraftApp) -> String {
    let params = new_params(app, Tool::CustomShape);
    app.run("tool.presets.new", params).unwrap()["name"].as_str().unwrap().to_owned()
}

/// Adds a triangle with its tip at `tip` to the library as `name`; the added shape's name.
fn add_triangle(app: &mut PhotocraftApp, name: &str, tip: f64) -> String {
    let path = Path::new(vec![Subpath::polygon(&[(0.0, 100.0), (tip, 0.0), (100.0, 100.0)])]);
    let params = json!({"name": name, "path": photocraft_engine::vector_cmds::path_json(&path)});
    app.run("shape.presets.new", params).unwrap()["name"].as_str().unwrap().to_owned()
}

fn chosen(app: &PhotocraftApp) -> String {
    chosen_shape(app).unwrap().name
}

/// Choosing the preset sets the picker's shape, and a drag draws it: the arrow to the right has its tip on the right.
#[test]
fn choosing_the_preset_brings_its_shape_back() {
    let mut app = app();
    app.ui.presets_ui.custom_shape = "Arrow Right".into();
    let name = save(&mut app);
    app.ui.presets_ui.custom_shape = "Arrow Left".into();
    app.ui.tool = Tool::Move;
    assert!(select(&mut app, &name));
    assert_eq!(app.ui.tool, Tool::CustomShape);
    assert_eq!(chosen(&app), "Arrow Right");

    crate::preset_panels::finish_custom_shape(&mut app, [100.0, 100.0, 100.0, 100.0], false, json!("#000000"), Value::Null, None);
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Shape(shape) = &layer.content else { panic!("a shape layer") };
    let tip = shape.path.subpaths[0].knots.iter().max_by(|a, b| a.anchor.x.total_cmp(&b.anchor.x)).unwrap().anchor;
    assert!((tip.y - 150.0).abs() < 1.0, "the arrow points right: {tip:?}");
}

/// A preset without a stored shape, and another tool's, leave the shape alone.
#[test]
fn presets_without_a_shape_keep_the_tools_shape() {
    let mut app = app();
    app.ui.presets_ui.custom_shape = "Arrow Left".into();
    app.run("tool.presets.new", json!({"name": "Old", "tool": Tool::CustomShape.id(), "options": {"toolOptions": {}}})).unwrap();
    assert!(select(&mut app, "Old"));
    assert_eq!(chosen(&app), "Arrow Left");
    assert!(new_params(&app, Tool::Rectangle)["options"].get("customShape").is_none(), "only a Custom Shape preset stores the shape");
}

/// A shape that was renamed is still the preset's shape, also with coordinates that JSON text rounds.
#[test]
fn a_renamed_shape_is_found_after_the_preset_was_saved_as_text() {
    let mut app = app();
    app.ui.presets_ui.custom_shape = add_triangle(&mut app, "Tent", 100.0 / 3.0);
    let params = new_params(&app, Tool::CustomShape);
    let saved: Value = serde_json::from_str(&params.to_string()).unwrap();
    let name = app.run("tool.presets.new", saved).unwrap()["name"].as_str().unwrap().to_owned();
    app.run("shape.presets.edit", json!({"action": "rename", "preset": "Tent", "name": "Roof"})).unwrap();
    app.ui.presets_ui.custom_shape = "Arrow Left".into();
    assert!(select(&mut app, &name));
    assert_eq!(chosen(&app), "Roof");
}

/// The preset's shape was deleted: the user and the caller are told, and a new shape of the same name is not used for it.
#[test]
fn a_deleted_shape_is_reported() {
    let mut app = app();
    app.ui.presets_ui.custom_shape = add_triangle(&mut app, "Tent", 20.0);
    let name = save(&mut app);
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Tent"})).unwrap();
    assert_eq!(add_triangle(&mut app, "Tent", 80.0), "Tent");
    app.ui.presets_ui.custom_shape = "Arrow Left".into();
    // Saved now: saving runs a successful command, which would itself clear the message later.
    let other = save(&mut app);
    app.ui.status.clear();

    let reply = app.run("tool.presets.select", json!({"preset": name})).unwrap();
    assert!(reply["warning"].as_str().unwrap().contains("Tent"), "{reply}");
    assert!(app.ui.status.contains("Tent"), "the status line says so: {:?}", app.ui.status);
    assert_eq!(chosen(&app), "Arrow Left");
    assert!(app.session.presets().tool_presets.iter().any(|preset| preset.name == name), "the preset stays");

    // The message is about that preset: it goes once another one is applied.
    assert!(app.ui.status.contains("Tent"), "the message is still up before the next preset: {:?}", app.ui.status);
    assert!(select(&mut app, &other));
    assert!(!app.ui.status.contains("Tent"), "an old message stays: {:?}", app.ui.status);
}
