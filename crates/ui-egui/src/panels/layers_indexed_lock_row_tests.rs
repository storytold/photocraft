//! The Lock row is greyed in an Indexed Color document only (#17606), and single locks where they do not apply (#32061).

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

use super::PhotoLayers;
use crate::PhotocraftApp;

/// Whether the Layers panel offers the locks for the active layer of a new transparent document in `mode`.
fn locks_enabled(mode: &str) -> bool {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let made = if mode == "indexed" { "rgb" } else { mode };
    app.run("file.new", json!({"width": 8, "height": 8, "mode": made, "background": "transparent"})).unwrap();
    if mode == "indexed" {
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    }
    let st = app.session.active().expect("open document");
    PhotoLayers::new(&app, st, &Default::default(), false, None).properties().expect("an active layer").locks_enabled
}

#[test]
fn the_lock_row_is_greyed_in_indexed_color_only() {
    assert!(!locks_enabled("indexed"), "Indexed Color greys the Lock row");
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        assert!(locks_enabled(mode), "{mode} keeps the Lock row");
    }
}

/// #32061: a layer without pixels of its own takes no pixel locks, a plain group no Lock position either. An artboard
/// and several layers with a pixel layer among them keep the row.
#[test]
fn locks_that_do_not_apply_to_the_layer_are_greyed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.expect("the new document's layer").0;
    let greyed = |app: &PhotocraftApp| {
        let st = app.session.active().expect("open document");
        let locks = PhotoLayers::new(app, st, &Default::default(), false, None).properties().expect("an active layer").locks_not_applicable;
        assert!(!locks.artboard && !locks.all, "every layer takes these two");
        (locks.transparency, locks.pixels, locks.position)
    };
    assert_eq!(greyed(&app), (false, false, false), "a pixel layer");
    for (command, params, expected) in [
        ("type.create", json!({"x": 4, "y": 20, "text": "Hi"}), (true, true, false)),
        ("shape.create", json!({"rect": [4, 4, 20, 20], "fill": "#336699"}), (true, true, false)),
        ("layer.smartObjects.convertToSmartObject", json!({}), (true, true, false)),
        ("layer.newAdjustmentLayer.levels", json!({}), (true, true, false)),
        ("layer.new.artboard", json!({"rect": [0, 0, 32, 32]}), (false, false, false)),
        ("layer.new.group", json!({}), (true, true, true)),
    ] {
        app.run(command, params).unwrap();
        assert_eq!(greyed(&app), expected, "{command}");
    }
    app.run("layer.select", json!({"layer": pixel, "mode": "add"})).unwrap();
    assert_eq!(greyed(&app), (false, false, false), "a group and a pixel layer");
}
