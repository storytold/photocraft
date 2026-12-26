//! #32316: Type › Anti-Alias checks the method of the topmost selected type layer, whatever the selection order.

use serde_json::json;

use super::checked;
use crate::PhotocraftApp;

#[test]
fn the_topmost_selected_type_layer_is_checked_in_either_selection_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    let [bottom, top] = ["crisp", "sharp"].map(|method| {
        let made = app.run("type.create", json!({"text": "A", "x": 10, "y": 40})).unwrap();
        app.run("type.edit", json!({"layer": made["layer"], "antialias": method})).unwrap();
        made["layer"].clone()
    });
    let pixels = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();

    // The pixel layer above both type layers never takes the check from them.
    for order in [vec![&bottom, &top], vec![&top, &bottom], vec![&top, &bottom, &pixels]] {
        for (i, layer) in order.iter().enumerate() {
            app.run("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
        }
        let on = ["sharp", "crisp"].map(|method| checked(&app, &format!("type.antiAlias.{method}")));
        assert_eq!(on, [Some(true), Some(false)], "selected in order {order:?}");
    }
}
