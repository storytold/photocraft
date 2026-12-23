//! Properties › Reset of a Hue/Saturation layer returns both sets to their defaults: the hidden Colorize set (#14747)
//! must not come back when Colorize is turned on after the Reset (CodeRabbit on #22789).

use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
use photocraft_engine::adjust_params;
use serde_json::json;

use crate::PhotocraftApp;

fn adjustment(app: &PhotocraftApp, id: LayerId) -> Adjustment {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Adjustment(a) => a.clone(),
        other => panic!("not an adjustment layer: {other:?}"),
    }
}

/// A new Hue/Saturation layer in the active document, and its id.
fn new_layer(app: &mut PhotocraftApp) -> LayerId {
    app.run("layer.newAdjustmentLayer.hueSaturation", json!({})).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

#[test]
fn reset_clears_the_hidden_colorize_set() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let id = new_layer(&mut app);
    app.run("layer.setAdjustment", json!({"layer": id.0, "colorize": true, "hue": 100, "saturation": 50, "lightness": 0})).unwrap();
    app.run("layer.setAdjustment", json!({"layer": id.0, "colorize": false, "hue": 20, "saturation": 10, "lightness": -5})).unwrap();
    assert!(matches!(adjustment(&app, id), Adjustment::HueSaturation { inactive: Some([100.0, 50.0, 0.0]), .. }), "the Colorize set is kept hidden");

    let edited = adjustment(&app, id);
    let params = crate::adjust_editors::layer_reset(&mut app, id, &edited);
    app.run("layer.setAdjustment", params).unwrap();
    assert_eq!(adjustment(&app, id), adjust_params::default_for("hueSaturation", ColorMode::Rgb).unwrap(), "Reset leaves a new layer's state");

    // Turning Colorize on afterwards gives what it gives on a new layer, not the Colorize set from before the Reset.
    app.run("layer.setAdjustment", json!({"layer": id.0, "colorize": true})).unwrap();
    let fresh = new_layer(&mut app);
    app.run("layer.setAdjustment", json!({"layer": fresh.0, "colorize": true})).unwrap();
    assert_eq!(adjustment(&app, id), adjustment(&app, fresh));
}
