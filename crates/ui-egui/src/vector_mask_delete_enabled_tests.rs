//! #30654: Layer › Vector Mask › Delete, Enable and Link are greyed while the active layer has no vector mask.
//! `vector_mask_add_enabled_tests` has the entries of a layer with one.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const EDIT: [&str; 3] = ["layer.vectorMask.delete", "layer.vectorMask.enabled", "layer.vectorMask.linked"];

/// The entries of [`EDIT`] the menu enables.
fn enabled(app: &PhotocraftApp) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    EDIT.into_iter().filter(|id| crate::menus::row(&rows, id).expect("in the Layer menu").enabled).collect()
}

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

#[test]
fn a_layer_without_a_vector_mask_greys_them_also_with_a_layer_mask_or_a_path() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 40, "height": 30, "background": "white"}));
    let none = Vec::<&str>::new();
    assert_eq!(enabled(&app), none, "the Background");
    run(&mut app, "type.create", json!({"x": 4, "y": 20, "text": "Type", "size": 12}));
    assert_eq!(enabled(&app), none, "a type layer");
    run(&mut app, "layer.new.layer", json!({}));
    assert_eq!(enabled(&app), none, "a pixel layer");
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    assert_eq!(enabled(&app), none, "with a layer mask");
    run(&mut app, "select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10}));
    run(&mut app, "select.toWorkPath", json!({}));
    assert_eq!(enabled(&app), none, "with a work path");
    run(&mut app, "layer.vectorMask.revealAll", json!({}));
    assert_eq!(enabled(&app), EDIT, "with a vector mask");
}
