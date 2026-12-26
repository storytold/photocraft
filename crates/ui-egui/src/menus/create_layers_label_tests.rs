//! Layer › Layer Style › Create Layer reads Create Layers when it would make two or more layers: the active layer has
//! two or more effects (switched-off ones count), or several layers are selected. Otherwise it reads Create Layer.
//! The command id stays the same, and the label follows effects being added or removed and the selection changing.

use super::*;
use serde_json::json;

const CREATE: &str = "layer.layerStyle.createLayer";

/// Layer › Layer Style › Create Layer's (id, label) as the menus and `ui.menu.list` report it.
fn create(app: &crate::PhotocraftApp) -> (String, String) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == CREATE).expect("Layer › Layer Style › Create Layer");
    (row.command.id.to_string(), row.label)
}

fn label(app: &crate::PhotocraftApp) -> String {
    create(app).1
}

#[test]
fn create_layers_label_follows_effect_count_and_selection() {
    // A 64 × 64 document with a layer "Paint" above the background, "Paint" active.
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let paint = app.session.active().unwrap().active_layer.unwrap().0;

    // No effects, or one: Create Layer, with the id unchanged.
    assert_eq!(create(&app), (CREATE.into(), "Create Layer".into()), "a layer without effects");
    app.run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    assert_eq!(create(&app), (CREATE.into(), "Create Layer".into()), "one effect");

    // Two effects: Create Layers.
    app.run("layer.layerStyle.dropShadow", json!({"distance": 6, "size": 3, "add": true})).unwrap();
    assert_eq!(create(&app), (CREATE.into(), "Create Layers".into()), "two effects");

    // Removing one brings Create Layer back.
    app.run("layer.layerStyle.clear", json!({"effect": 0})).unwrap();
    assert_eq!(label(&app), "Create Layer", "one effect is left");
    app.run("layer.layerStyle.dropShadow", json!({"distance": 12, "add": true})).unwrap();
    assert_eq!(label(&app), "Create Layers", "a second effect again");
    app.run("layer.layerStyle.clear", json!({"effect": 0})).unwrap();
    assert_eq!(label(&app), "Create Layer", "one effect is left, again");

    // A switched-off effect still counts.
    app.run("layer.layerStyle.clear", json!({})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 3, "enabled": false})).unwrap();
    app.run("layer.layerStyle.dropShadow", json!({"distance": 6, "size": 3, "add": true})).unwrap();
    assert_eq!(label(&app), "Create Layers", "one effect is off, but both are on the layer");
    app.run("layer.layerStyle.clear", json!({})).unwrap();

    // Several selected layers: Create Layers, whatever the active layer holds.
    app.run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    app.run("layer.new.layer", json!({"name": "Second"})).unwrap();
    let second = app.session.active().unwrap().active_layer.unwrap().0;
    assert_eq!(label(&app), "Create Layer", "the new layer has no effects and one layer is selected");
    app.run("layer.select", json!({"layers": [paint, second]})).unwrap();
    assert_eq!(label(&app), "Create Layers", "two layers selected");
    app.run("layer.select", json!({"layer": paint})).unwrap();
    assert_eq!(label(&app), "Create Layer", "back to one layer with one effect");
}
