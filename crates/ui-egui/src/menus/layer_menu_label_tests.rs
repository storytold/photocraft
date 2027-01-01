//! The Layer menu and ui.menu.list name the same selection (#30548).

use serde_json::json;

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

fn check(app: &mut PhotocraftApp, expected: &[(&str, &str)]) {
    let rows = menu_rows(app);
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("the list replies at once") };
    for &(id, label) in expected {
        let item = row(&rows, id).unwrap();
        assert_eq!(item.label, label, "{id}");
        let listed = answer["result"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(listed["label"], label, "{id}");
        assert_eq!(listed["enabled"], item.enabled);
    }
}

/// Gives the active layer some pixels, so it has bounds to slice.
fn paint_active_layer(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

#[test]
fn the_merge_label_follows_one_layer_and_the_slice_label_follows_several() {
    let mut app = app();
    check(&mut app, &[("layer.mergeLayers", "Merge Layers")]);
    assert!(!row(&menu_rows(&app), "layer.mergeLayers").unwrap().enabled);
    let original = menu_rows(&app);
    let lower = app.run("layer.new.layer", json!({"name": "Lower"})).unwrap()["layer"].clone();
    paint_active_layer(&mut app);
    let upper = app.run("layer.new.layer", json!({"name": "Upper"})).unwrap()["layer"].clone();
    paint_active_layer(&mut app);
    check(&mut app, &[("layer.mergeLayers", "Merge Down")]);
    let renamed = menu_rows(&app);
    let merge = row(&renamed, "layer.mergeLayers").unwrap();
    assert!(merge.enabled);
    assert_eq!(merge.shortcut, row(&original, "layer.mergeLayers").unwrap().shortcut);
    app.run("layer.hideLayers", json!({})).unwrap();
    check(&mut app, &[("layer.hideLayers", "Show Layers"), ("layer.mergeLayers", "Merge Layers")]);
    app.run("layer.select", json!({"layers": [lower, upper]})).unwrap();
    check(&mut app, &[("layer.hideLayers", "Hide Layers"), ("layer.mergeLayers", "Merge Layers"), ("layer.newLayerBasedSlice", "New Layer Based Slices")]);
}

#[test]
fn the_slice_label_stays_singular_when_the_command_makes_one_slice() {
    let mut app = app();
    let filled = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    paint_active_layer(&mut app);
    let empty = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let slice = "layer.newLayerBasedSlice";
    // The last layer listed becomes the active one, which the command slices; the empty one
    // beside it can't take a slice, so the command falls back to the active layer alone.
    app.run("layer.select", json!({"layers": [empty, filled]})).unwrap();
    let bounds = photocraft_engine::slice_cmds::layer_based_bounds(&app.session, &json!({})).unwrap();
    assert_eq!(bounds.len(), 1);
    check(&mut app, &[(slice, "New Layer Based Slice")]);
    let rows = menu_rows(&app);
    assert_eq!(row(&rows, slice).unwrap().enabled, is_enabled(&app, slice));
    // Two layers that both take a slice are plural again.
    app.run("layer.select", json!({"layers": [empty]})).unwrap();
    paint_active_layer(&mut app);
    app.run("layer.select", json!({"layers": [filled, empty]})).unwrap();
    let bounds = photocraft_engine::slice_cmds::layer_based_bounds(&app.session, &json!({})).unwrap();
    assert_eq!(bounds.len(), 2);
    check(&mut app, &[(slice, "New Layer Based Slices")]);
}

#[test]
fn a_group_is_named_but_does_not_make_the_slice_plural() {
    let mut app = app();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let group = app.run("layer.new.group", json!({})).unwrap()["layer"].clone();
    check(&mut app, &[("layer.renameLayer", "Rename Group…"), ("layer.hideLayers", "Hide Group"), ("layer.mergeLayers", "Merge Group")]);
    app.run("layer.select", json!({"layers": [layer, group]})).unwrap();
    check(&mut app, &[("layer.newLayerBasedSlice", "New Layer Based Slice")]);
    // The command decides availability independently of the singular or plural label (#33703).
    let slice = "layer.newLayerBasedSlice";
    assert_eq!(row(&menu_rows(&app), slice).unwrap().enabled, is_enabled(&app, slice));
}

#[test]
fn a_frame_keeps_the_layer_names() {
    let mut app = app();
    app.run("layer.new.frame", json!({"x": 4, "y": 4, "width": 16, "height": 12})).unwrap();
    check(&mut app, &[("layer.renameLayer", "Rename Layer…"), ("layer.hideLayers", "Hide Layers")]);
}

#[test]
fn an_artboard_has_its_own_names() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 24})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let board = app.run("layer.new.artboardFromLayers", json!({"name": "Board"})).unwrap()["layer"].clone();
    app.run("layer.select", json!({"layer": board})).unwrap();
    check(&mut app, &[("layer.renameLayer", "Rename Artboard…"), ("layer.hideLayers", "Hide Artboard"), ("layer.ungroupLayers", "Ungroup Artboards")]);
}
