//! #32112: a style dropped on the canvas goes to the layer under the drop point and makes it active, in one History
//! step; dropped where only the Background is, the Background becomes active and takes nothing.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;

/// A document with a white Background, a group holding a layer with red pixels in its top left corner, and an empty
/// layer on top that is active.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    let background = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = active(&app);
    app.session
        .edit("paint", |doc, _| {
            doc.layer_mut(pixels).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 40, 40), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let top = active(&app);
    (app, background, pixels, top)
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn effects(app: &PhotocraftApp, id: LayerId) -> Vec<&'static str> {
    app.session.active().unwrap().doc.layer(id).unwrap().effects.items.iter().map(|e| e.label()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_drop_on_pixels_styles_that_layer_and_makes_it_active_in_one_step() {
    let (mut app, _, pixels, top) = app();
    let before = steps(&app);
    let reply = app.run("style.presets.apply", json!({"preset": "Drop Shadow", "at": [10, 10]})).unwrap();
    assert_eq!(reply["layers"], json!([pixels.0]));
    assert_eq!(effects(&app, pixels), ["Drop Shadow"], "the layer inside the group under the pointer");
    assert!(effects(&app, top).is_empty(), "the active layer stays as it was");
    assert_eq!(active(&app), pixels);
    assert_eq!(app.session.active().unwrap().selected_layers(), &[pixels]);
    let history = &app.session.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (before + 1, Some("Apply Style")));
    app.run("edit.undo", json!({})).unwrap();
    assert!(effects(&app, pixels).is_empty());
}

#[test]
fn a_drop_where_only_the_background_is_selects_it_and_applies_nothing() {
    let (mut app, background, pixels, top) = app();
    let before = steps(&app);
    let reply = app.run("style.presets.apply", json!({"preset": "Drop Shadow", "at": [100, 100]})).unwrap();
    assert_eq!(reply["layers"], json!([]));
    assert_eq!(active(&app), background);
    let doc = &app.session.active().unwrap().doc;
    assert!(doc.is_background(background), "the Background stays the Background");
    for id in [background, pixels, top] {
        assert!(effects(&app, id).is_empty());
    }
    assert_eq!(steps(&app), before, "nothing to undo");
}

/// Pins unchanged behaviour: without a drop point, or with one outside the canvas, the active layer takes the style.
#[test]
fn without_a_point_on_the_canvas_the_selected_layers_take_it() {
    for params in [json!({"preset": "Drop Shadow"}), json!({"preset": "Drop Shadow", "at": [500, 10]})] {
        let (mut app, _, pixels, top) = app();
        app.run("style.presets.apply", params.clone()).unwrap();
        assert_eq!((effects(&app, top), effects(&app, pixels).len()), (vec!["Drop Shadow"], 0), "{params}");
        assert_eq!(active(&app), top);
    }
}

#[test]
fn a_malformed_point_is_an_error() {
    let (mut app, _, pixels, top) = app();
    for at in [json!("x"), json!([1]), json!([1.5, 2]), json!([1, 2, 3]), json!([i64::MAX, 0])] {
        assert!(app.run("style.presets.apply", json!({"preset": "Drop Shadow", "at": at})).is_err(), "{at}");
    }
    assert!(effects(&app, pixels).is_empty() && effects(&app, top).is_empty());
}
