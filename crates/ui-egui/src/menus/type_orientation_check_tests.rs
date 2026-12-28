//! #32349: Type › Orientation checks the orientation of the topmost selected type layer, whatever the selection order.

use serde_json::json;

use super::checked;
use crate::PhotocraftApp;

#[test]
fn orientation_checks_the_top_selected_type_layer_in_either_click_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    let [bottom, top] = ["Bottom", "Top"].map(|text| app.run("type.create", json!({"text": text, "size": 12})).unwrap()["layer"].clone());
    app.run("type.orientation.vertical", json!({"layer": top})).unwrap();
    let pixels = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();

    // The pixel layer above both type layers never takes the check from them.
    for order in [vec![&bottom, &top], vec![&top, &bottom], vec![&top, &pixels], vec![&top, &bottom, &pixels]] {
        for (i, layer) in order.iter().enumerate() {
            app.run("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
        }
        let on = ["vertical", "horizontal"].map(|o| checked(&app, &format!("type.orientation.{o}")));
        assert_eq!(on, [Some(true), Some(false)], "selected in order {order:?}");
    }
}
