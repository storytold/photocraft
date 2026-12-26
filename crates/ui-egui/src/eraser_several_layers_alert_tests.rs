//! #28517: an Eraser press with more than one layer selected opens the reference application's alert with OK, before
//! the active layer's own alert or rasterize question, erases nothing and adds no History step.

use std::sync::Arc;

use serde_json::json;

use super::Tool;
use super::brush_refusal_alert_tests::{active, app, refused};

#[test]
fn a_group_and_a_smart_object_selected_refuse_the_eraser_whichever_is_active() {
    let mut app = app(Tool::Eraser);
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#1e1edc"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = active(&app);

    // Alone the smart object asks to be rasterized and the group has an alert of its own.
    for (first, second) in [(smart, group), (group, smart)] {
        app.run("layer.select", json!({"layers": [first, second]})).unwrap();
        app.sync_views();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        let doc = Arc::clone(&app.session.active().unwrap().doc);
        refused(&mut app, "Could not use the eraser because more than one layer is selected.");
        assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing erased");
    }
}
