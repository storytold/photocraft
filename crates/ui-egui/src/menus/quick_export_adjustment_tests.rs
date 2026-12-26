//! #30550: Layer › Quick Export as PNG is greyed while one adjustment layer is the only selected layer.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn add(app: &mut PhotocraftApp, id: &str, params: Value) -> LayerId {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    app.session.active().unwrap().active_layer.unwrap()
}

/// The entry as the Layer menu shows it.
fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), "layer.quickExportAsPng").expect("in the Layer menu").enabled
}

#[test]
fn only_a_single_adjustment_layer_greys_quick_export() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    assert!(enabled(&app), "the Background");
    let pixels = add(&mut app, "layer.new.layer", json!({}));
    assert!(enabled(&app), "a pixel layer");
    add(&mut app, "type.create", json!({"x": 4, "y": 20, "text": "Type", "size": 12}));
    assert!(enabled(&app), "a type layer");
    add(&mut app, "shape.create", json!({"kind": "rect", "rect": [5, 5, 20, 20], "fill": "#cc3333"}));
    assert!(enabled(&app), "a shape layer");

    let adjustment = add(&mut app, "layer.newAdjustmentLayer.hueSaturation", json!({}));
    let content = &app.session.active().unwrap().doc.layer(adjustment).unwrap().content;
    assert!(matches!(content, LayerContent::Adjustment(_)));
    assert!(!enabled(&app), "an adjustment layer");
    // Not measured, so as before: an adjustment layer among several selected layers, whichever is active.
    for (first, active) in [(pixels, adjustment), (adjustment, pixels)] {
        app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        assert!(enabled(&app), "with a pixel layer");
    }
}
