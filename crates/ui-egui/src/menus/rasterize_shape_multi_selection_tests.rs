//! #30596: Layer › Rasterize › Shape is greyed while a type layer and a shape layer are selected together.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const SHAPE: &str = "layer.rasterize.shape";
const TYPE: &str = "layer.rasterize.type";
const FILL: &str = "layer.rasterize.fillContent";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app
}

fn add(app: &mut PhotocraftApp, id: &str, params: Value) -> LayerId {
    app.run(id, params).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

fn shape(app: &mut PhotocraftApp) -> LayerId {
    add(app, "shape.create", json!({"kind": "rect", "rect": [5, 5, 20, 20], "fill": "#cc3333"}))
}

/// Selects both layers, `active` as the active one.
fn select(app: &mut PhotocraftApp, first: LayerId, active: LayerId) {
    app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.selected_layers().len(), st.active_layer), (2, Some(active)));
}

fn enabled(app: &PhotocraftApp) -> [bool; 3] {
    [SHAPE, TYPE, FILL].map(|id| crate::menus::is_enabled(app, id))
}

#[test]
fn a_type_and_a_shape_layer_grey_shape_and_keep_type_whichever_is_active() {
    let mut app = app();
    let shape = shape(&mut app);
    assert_eq!(enabled(&app), [true, false, true], "the shape layer alone takes Fill Content too (#30586)");
    let text = add(&mut app, "type.create", json!({"x": 10, "y": 40, "text": "Type", "size": 12}));
    for (first, active) in [(shape, text), (text, shape)] {
        select(&mut app, first, active);
        assert_eq!(enabled(&app), [false, true, false]);
    }
}

/// Not measured, so as before: two shape layers, and a shape layer with a pixel layer.
#[test]
fn other_selections_with_a_shape_layer_keep_shape() {
    let mut app = app();
    let first = shape(&mut app);
    let second = shape(&mut app);
    select(&mut app, first, second);
    assert!(crate::menus::is_enabled(&app, SHAPE), "two shape layers");
    assert!(!crate::menus::is_enabled(&app, FILL), "Fill Content takes one shape layer (#30586)");
    let pixels = add(&mut app, "layer.new.layer", json!({}));
    select(&mut app, first, pixels);
    assert!(crate::menus::is_enabled(&app, SHAPE), "a shape layer and a pixel layer");
}
