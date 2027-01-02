//! #30934: the Custom Shape tool keeps its shape when that shape is deleted from the library, until another is picked.

use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::LayerContent;
use photocraft_engine::presets::shapes::{ShapePreset, all_groups};
use serde_json::{Value, json};

use super::{PresetEvent, PresetFooterEvent, PresetKey, SHAPES, apply, chosen_shape, finish_custom_shape, shape_keys, shape_picker};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The Custom Shape tool with the library's Diamond, which the Shapes panel has selected too.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::CustomShape;
    app.ui.presets_ui.custom_shape = "Diamond".into();
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), "Diamond".into());
    app
}

fn panel(app: &mut PhotocraftApp, event: PresetEvent<PresetKey>) {
    apply(app, &egui::Context::default(), SHAPES, &[], &[], vec![event]);
}

fn listed(app: &PhotocraftApp, name: &str) -> bool {
    all_groups(&app.session).iter().any(|g| g.items.iter().any(|s| s.name == name))
}

/// The layer a 100 px drag of the tool draws: its name and its path's knots.
fn drag(app: &mut PhotocraftApp) -> (String, usize) {
    let before = app.session.active().unwrap().doc.layers.len();
    finish_custom_shape(app, [100.0, 100.0, 100.0, 100.0], false, json!("#000000"), Value::Null, None);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers.len(), before + 1, "the drag draws a layer: {}", app.ui.status);
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Shape(shape) = &layer.content else { panic!("a shape layer") };
    (layer.name.clone(), knots(&shape.path))
}

fn knots(path: &photocraft_doc::Path) -> usize {
    path.subpaths.iter().map(|sp| sp.knots.len()).sum()
}

/// The tool still has `diamond` and draws it, in layers numbered as before the delete.
fn assert_kept(app: &mut PhotocraftApp, diamond: &ShapePreset, how: &str) {
    assert!(!listed(app, "Diamond"), "{how}: the library lost the shape");
    assert_eq!(chosen_shape(app).as_ref(), Some(diamond), "{how}: the tool keeps its shape");
    assert_eq!(drag(app), ("Diamond 1".to_owned(), knots(&diamond.path)), "{how}");
    assert_eq!(drag(app).0, "Diamond 2", "{how}");
    assert!(!app.ui.status_error, "{how}: {}", app.ui.status);
}

/// A way to delete the Diamond.
type Delete = fn(&mut PhotocraftApp);

#[test]
fn every_way_to_delete_the_shape_leaves_it_with_the_tool() {
    let ways: [(&str, Delete); 4] = [
        ("the command", |app| {
            app.run("shape.presets.edit", json!({"action": "delete", "preset": "Diamond"})).unwrap();
        }),
        ("the panel's Delete button", |app| panel(app, PresetEvent::Footer(PresetFooterEvent::Delete))),
        ("the panel's row menu", |app| panel(app, PresetEvent::Delete(PresetKey::Item("Diamond".into())))),
        ("deleting its group", |app| {
            let group = all_groups(&app.session).into_iter().find(|g| g.items.iter().any(|s| s.name == "Diamond")).unwrap().name;
            panel(app, PresetEvent::Delete(PresetKey::Group(group)));
        }),
    ];
    for (how, delete) in ways {
        let mut app = app();
        let diamond = chosen_shape(&app).unwrap();
        delete(&mut app);
        assert_kept(&mut app, &diamond, how);
        // Another delete changes nothing for the tool.
        if listed(&app, "Star") {
            app.run("shape.presets.edit", json!({"action": "delete", "preset": "Star"})).unwrap();
        }
        assert_eq!(chosen_shape(&app), Some(diamond), "{how}");
    }
}

/// The shape the tool starts with is kept too.
#[test]
fn the_default_shape_is_kept() {
    let mut app = app();
    app.ui.presets_ui.custom_shape.clear();
    let heart = chosen_shape(&app).unwrap();
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Heart"})).unwrap();
    assert_eq!(chosen_shape(&app), Some(heart));
    assert_eq!(drag(&mut app).0, "Heart 1");
}

/// Of two defined shapes of one name, the tool keeps drawing the deleted one, not the one left.
#[test]
fn a_shape_left_with_the_same_name_is_not_taken_for_it() {
    for manager in [false, true] {
        let mut app = app();
        for knots in [json!([[10, 10], [90, 10], [50, 80]]), json!([[100, 100], [200, 100], [200, 200], [100, 200]])] {
            app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
            app.run("edit.defineCustomShape", json!({"name": "Mine"})).unwrap();
        }
        let groups = all_groups(&app.session);
        let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).pop().unwrap();
        app.ui.presets_ui.custom_shape = keys[1].clone();
        if manager {
            app.run("edit.presets.presetManager", json!({"action": "delete", "kind": "customShapes", "index": 1})).unwrap();
        } else {
            panel(&mut app, PresetEvent::Delete(PresetKey::Item(keys[1].clone())));
        }
        assert!(listed(&app, "Mine"), "the triangle stays");
        assert_eq!(drag(&mut app), ("Mine 1".to_owned(), 4), "the square is drawn");
    }
}

/// Another pick replaces the deleted shape for good.
#[test]
fn picking_another_shape_replaces_it() {
    let mut app = app();
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Diamond"})).unwrap();
    panel(&mut app, PresetEvent::select(PresetKey::Item("Star".into()), Default::default()));
    assert_eq!(chosen_shape(&app).unwrap().name, "Star");
    assert_eq!(drag(&mut app).0, "Star 1");
    assert!(!listed(&app, "Diamond"));
}

/// The options bar's Shape field still shows the deleted shape, and showing it changes nothing.
#[test]
fn the_field_shows_the_deleted_shape() {
    let mut app = app();
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Diamond"})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(600.0, 400.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| shape_picker(app, ui), app);
    h.run_steps(4);
    let value = h.get_by_label("Shape").accesskit_node().value();
    assert_eq!(value.as_deref(), Some("Diamond"));
    assert_eq!(chosen_shape(h.state()).unwrap().name, "Diamond");
}

/// A tool preset made now stores no other shape in its place.
#[test]
fn a_tool_preset_stores_no_other_shape() {
    let mut app = app();
    let params = |app: &PhotocraftApp| crate::preset_panels::tool_presets::new_params(app, Tool::CustomShape);
    assert_eq!(params(&app)["options"]["customShape"]["name"], "Diamond");
    panel(&mut app, PresetEvent::Footer(PresetFooterEvent::Delete));
    assert_eq!(params(&app)["options"]["customShape"], Value::Null);
}

/// A padded action deletes like the engine takes it, and the tool keeps its shape.
#[test]
fn a_padded_action_leaves_the_shape_with_the_tool() {
    let mut app = app();
    let diamond = chosen_shape(&app).unwrap();
    app.run("shape.presets.edit", json!({"action": " delete ", "preset": "Diamond"})).unwrap();
    assert_kept(&mut app, &diamond, "a padded action");
}

/// A shape that stays in the library after a command moved its position is re-keyed, not taken for a deleted one.
#[test]
fn a_shape_whose_position_shifted_stays_in_the_library() {
    let mut app = app();
    let knots = [
        json!([[10, 10], [90, 10], [50, 80]]),
        json!([[100, 100], [200, 100], [200, 200], [100, 200]]),
        json!([[0, 0], [50, 0], [80, 40], [40, 90], [-10, 40]]),
    ];
    for knots in knots {
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "Mine"})).unwrap();
    }
    let groups = all_groups(&app.session);
    let group = groups.last().unwrap().name.clone();
    let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).pop().unwrap();
    app.ui.presets_ui.custom_shape = keys[1].clone();
    let square = chosen_shape(&app).unwrap();
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Mine", "group": group, "position": 0})).unwrap();
    assert_eq!(chosen_shape(&app), Some(square), "the tool keeps the square");
    assert!(app.ui.presets_ui.deleted_shape().is_none(), "the square is still in the library");
    let params = crate::preset_panels::tool_presets::new_params(&app, Tool::CustomShape);
    assert_eq!(params["options"]["customShape"]["name"], "Mine", "a tool preset still stores it");
}

/// A deleted shape named like a panel key is drawn in a layer of that name.
#[test]
fn a_deleted_name_like_a_key_names_its_layer() {
    let mut app = app();
    let literal = "Heart\u{1f}Symbols\u{1f}0";
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": literal})).unwrap();
    let groups = all_groups(&app.session);
    let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).pop().unwrap();
    app.ui.presets_ui.custom_shape = keys.last().unwrap().clone();
    let shape = chosen_shape(&app).unwrap();
    assert_eq!(shape.name, literal);
    panel(&mut app, PresetEvent::Delete(PresetKey::Item(keys.last().unwrap().clone())));
    assert!(!listed(&app, literal));
    assert_eq!(chosen_shape(&app), Some(shape));
    assert_eq!(drag(&mut app).0, format!("{literal} 1"));
}

/// A shape name's own spaces stay when the tool draws it after a delete.
#[test]
fn a_padded_name_keeps_its_spaces() {
    let mut app = app();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
    app.run("edit.defineCustomShape", json!({"name": "Badge "})).unwrap();
    let groups = all_groups(&app.session);
    let keys = shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).pop().unwrap();
    app.ui.presets_ui.custom_shape = keys.last().unwrap().clone();
    let badge = chosen_shape(&app).unwrap();
    assert_eq!(badge.name, "Badge ");
    app.run("shape.presets.edit", json!({"action": "delete", "preset": "Badge "})).unwrap();
    assert_eq!(chosen_shape(&app), Some(badge));
    assert_eq!(drag(&mut app).0, "Badge  1");
}
