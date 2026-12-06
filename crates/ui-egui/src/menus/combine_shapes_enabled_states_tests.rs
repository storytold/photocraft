//! #18450: Layer › Combine Shapes is enabled only with two or more selected shape layers.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::menus::enable_rules::disabled;

fn shape_layer(app: &mut PhotocraftApp) -> u64 {
    app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 30]})).unwrap()["layer"].as_u64().unwrap()
}

fn select(app: &mut PhotocraftApp, ids: &[u64], active: u64) {
    let layers: Vec<LayerId> = ids.iter().map(|id| LayerId(*id)).collect();
    photocraft_engine::layer_multi_cmds::set_selection(&mut app.session, layers, Some(LayerId(active)), None).unwrap();
}

fn app_with_two_shapes() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    let a = shape_layer(&mut app);
    let b = shape_layer(&mut app);
    (app, a, b)
}

#[test]
fn one_shape_layer_greys_combine_shapes() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    shape_layer(&mut app);
    assert!(disabled(&app, "layer.combineShapes.unite"));
    assert!(disabled(&app, "layer.combineShapes.subtractFrontShape"));
}

#[test]
fn two_shape_layers_enable_combine_shapes() {
    let (mut app, a, b) = app_with_two_shapes();
    select(&mut app, &[a, b], b);
    assert!(!disabled(&app, "layer.combineShapes.unite"));
    assert!(!disabled(&app, "layer.combineShapes.excludeOverlappingShapes"));
}

#[test]
fn shape_plus_pixel_greys_combine_shapes_whichever_is_active() {
    let (mut app, a, _) = app_with_two_shapes();
    let pixel = app.run("layer.new.layer", json!({"name": "Pixel"})).unwrap()["layer"].as_u64().unwrap();
    select(&mut app, &[a, pixel], a);
    assert!(disabled(&app, "layer.combineShapes.unite"), "shape active");
    select(&mut app, &[a, pixel], pixel);
    assert!(disabled(&app, "layer.combineShapes.unite"), "pixel active");
}

#[test]
fn two_shapes_and_a_pixel_layer_disable_and_refuse_combine_shapes() {
    let (mut app, a, b) = app_with_two_shapes();
    let pixel = app.run("layer.new.layer", json!({"name": "Pixel"})).unwrap()["layer"].as_u64().unwrap();
    for active in [a, pixel] {
        select(&mut app, &[a, b, pixel], active);
        let state = app.session.active().unwrap();
        let before = state.doc.clone();
        let steps = state.history.past_len();
        for op in ["unite", "subtractFrontShape", "intersectShapeAreas", "excludeOverlappingShapes"] {
            let id = format!("layer.combineShapes.{op}");
            assert!(disabled(&app, &id), "{id}, active {active}");
            let error = app.session.execute(&id, json!({})).unwrap_err();
            assert!(error.to_string().contains("shape layers"), "{error}");
            let state = app.session.active().unwrap();
            assert!(state.doc == before, "{id} changed the document");
            assert_eq!(state.history.past_len(), steps);
        }
    }
}
