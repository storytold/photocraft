//! Layer › Vector Mask is greyed on a shape layer and on a solid colour fill layer with a vector mask (#30656).

use serde_json::json;

use crate::PhotocraftApp;

/// The enabled entries of Layer › Vector Mask for the active layer.
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app);
    let entries: Vec<_> = rows.iter().filter(|row| row.path == ["Layer", "Vector Mask"]).collect();
    assert!(!entries.is_empty(), "the submenu is listed");
    let ids = entries.into_iter().filter(|row| row.enabled).map(|row| row.command.id.to_string());
    ids.filter(|id| !id.is_empty()).collect() // separators have no id
}

#[test]
fn a_shape_layer_and_a_solid_fill_with_a_vector_mask_grey_every_entry() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let none: [&str; 0] = [];
    let edit = ["layer.vectorMask.delete", "layer.vectorMask.enabled", "layer.vectorMask.linked"];
    let run = |app: &mut PhotocraftApp, id: &str, params| app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut app, "file.new", json!({"width": 40, "height": 30}));

    run(&mut app, "shape.create", json!({"kind": "rect", "rect": [4, 4, 10, 10]}));
    assert_eq!(enabled(&app), none, "a shape layer");

    run(&mut app, "layer.newFillLayer.solidColor", json!({"color": "#0000ff"}));
    let adds = enabled(&app);
    for id in ["layer.vectorMask.revealAll", "layer.vectorMask.hideAll"] {
        assert!(adds.iter().any(|on| on == id), "a solid fill without a vector mask offers {id}: {adds:?}");
    }
    run(&mut app, "layer.vectorMask.revealAll", json!({}));
    assert_eq!(enabled(&app), none, "a solid fill with a vector mask");

    // Not measured, so a gradient fill stays as it was.
    run(&mut app, "layer.newFillLayer.gradient", json!({}));
    run(&mut app, "layer.vectorMask.revealAll", json!({}));
    assert_eq!(enabled(&app), edit, "a gradient fill with a vector mask");

    run(&mut app, "layer.newAdjustmentLayer.invert", json!({}));
    run(&mut app, "layer.vectorMask.revealAll", json!({}));
    assert_eq!(enabled(&app), edit, "an adjustment layer with a vector mask");
}
