//! #30552: Layer › Rename Layer… is greyed on the Background and in Indexed and Bitmap documents.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const RENAME: &str = "layer.renameLayer";

fn app(new: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    app
}

/// The entry as the Layer menu shows it.
fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), RENAME).expect("in the Layer menu").enabled
}

fn background(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().doc.background().expect("a Background").id
}

#[test]
fn the_background_greys_it_and_any_other_layer_does_not() {
    let mut app = app(json!({"width": 32, "height": 24, "background": "white"}));
    assert!(!enabled(&app), "a document with only a Background");
    let background = background(&app);
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    let ink = app.session.active().unwrap().active_layer.unwrap();
    assert!(enabled(&app), "a pixel layer");
    app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
    assert!(!enabled(&app), "the Background beside another layer");
    // Not measured, so as before: the Background selected together with another layer.
    app.run("layer.select", json!({"layer": ink.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert!(enabled(&app));
}

#[test]
fn indexed_and_bitmap_documents_grey_it() {
    let mut indexed = app(json!({"width": 32, "height": 24, "background": "transparent"}));
    assert!(enabled(&indexed), "a transparent RGB document has an ordinary layer");
    indexed.run("image.mode.indexedColor", json!({})).unwrap();
    assert!(!enabled(&indexed));
    let mut bitmap = app(json!({"width": 32, "height": 24, "mode": "grayscale", "background": "white"}));
    bitmap.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert!(!enabled(&bitmap));
}
