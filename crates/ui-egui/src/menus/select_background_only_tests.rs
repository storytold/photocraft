//! Layer selection needs more than a lone Background (#31844).

use serde_json::json;

#[test]
fn layer_entries_follow_the_presence_of_another_layer() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    let entries = ["select.allLayers", "select.deselectLayers", "select.findLayers", "select.isolateLayers"];
    for id in entries {
        assert!(!crate::menus::is_enabled(&app, id), "{id}");
        assert!(super::refusal(&app, id, &json!({})).is_some(), "{id}");
    }
    app.run("layer.new.layer", json!({})).unwrap();
    for id in entries {
        assert!(crate::menus::is_enabled(&app, id), "{id}");
        assert!(super::refusal(&app, id, &json!({})).is_none(), "{id}");
    }
}
