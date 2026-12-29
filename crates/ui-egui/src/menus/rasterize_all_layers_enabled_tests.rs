//! #30595: Layer › Rasterize › All Layers is greyed when nothing in the document needs rasterizing, and enabled
//! whichever layer is selected once there is a type, shape, fill or smart object layer, or a vector mask.

use serde_json::json;

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

fn all_layers_enabled(app: &PhotocraftApp) -> bool {
    let rows = menu_rows(app);
    row(&rows, "layer.rasterize.allLayers").expect("Rasterize > All Layers").enabled
}

fn layer_ids(app: &PhotocraftApp) -> Vec<u64> {
    app.session.active().unwrap().doc.walk().iter().map(|(_, _, l)| l.id.0).collect()
}

/// The new layer's id, taken as the one that wasn't there before `add`.
fn add(app: &mut PhotocraftApp, command: &str, params: serde_json::Value) -> u64 {
    let before = layer_ids(app);
    app.run(command, params).unwrap();
    *layer_ids(app).iter().find(|id| !before.contains(id)).expect("a new layer")
}

#[test]
fn background_and_an_empty_pixel_layer_grey_all_layers() {
    let mut app = app();
    assert!(!all_layers_enabled(&app), "lone Background");
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(!all_layers_enabled(&app), "Background and an empty pixel layer");
    app.run("layer.new.group", json!({})).unwrap();
    assert!(!all_layers_enabled(&app), "plus an empty group");
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(!all_layers_enabled(&app), "plus an adjustment layer");
}

#[test]
fn each_kind_enables_all_layers_whichever_layer_is_selected() {
    type Make = fn(&mut PhotocraftApp) -> u64;
    let kinds: [(&str, Make); 4] = [
        ("shape", |a| add(a, "shape.create", json!({"kind": "rect", "rect": [4, 4, 20, 20], "fill": "#ff0000"}))),
        ("type", |a| add(a, "type.create", json!({"text": "A", "x": 2, "y": 12}))),
        ("fill", |a| add(a, "layer.newFillLayer.solidColor", json!({"color": "#336699"}))),
        ("smart", |a| {
            let id = add(a, "shape.create", json!({"kind": "rect", "rect": [4, 4, 20, 20], "fill": "#ff0000"}));
            a.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let smart = a.session.active().unwrap().doc.walk().iter().any(|(_, _, l)| matches!(l.content, photocraft_doc::LayerContent::Smart(_)));
            assert!(smart, "converted to a smart object");
            id
        }),
    ];
    for (name, make) in kinds {
        let mut app = app();
        app.run("layer.new.layer", json!({})).unwrap();
        make(&mut app);
        for id in layer_ids(&app) {
            app.run("layer.select", json!({"layer": id})).unwrap();
            assert!(all_layers_enabled(&app), "{name}: enabled with layer {id} selected");
        }
    }
}

#[test]
fn a_vector_mask_enables_all_layers() {
    let mut app = app();
    let id = add(&mut app, "layer.new.layer", json!({}));
    assert!(!all_layers_enabled(&app));
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.walk().iter().any(|(_, _, l)| l.vector_mask.is_some()), "the mask exists");
    assert!(all_layers_enabled(&app));
}

#[test]
fn a_shape_inside_a_group_enables_all_layers() {
    let mut app = app();
    let group = add(&mut app, "layer.new.group", json!({}));
    app.run("layer.select", json!({"layer": group})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [4, 4, 20, 20], "fill": "#ff0000"})).unwrap();
    let nested = app.session.active().unwrap().doc.walk().iter().any(|(_, depth, l)| *depth > 0 && matches!(l.content, photocraft_doc::LayerContent::Shape(_)));
    assert!(nested, "the shape sits inside the group");
    assert!(all_layers_enabled(&app));
}
