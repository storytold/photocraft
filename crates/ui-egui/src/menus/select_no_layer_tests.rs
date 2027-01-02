//! The Select menu without an active layer or pixel selection (#31845).
use crate::PhotocraftApp;
use serde_json::json;

#[test]
fn menu_refuses_layer_actions_but_engine_deselect_stays_harmless() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":24,"height":24})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.deselectLayers", json!({})).unwrap();
    for id in ["select.deselectLayers", "select.colorRange", "select.focusArea", "select.subject", "select.sky", "select.loadSelection"] {
        assert!(!crate::menus::is_enabled(&app, id), "{id}");
        assert!(super::refusal(&app, id, &json!({})).is_some(), "{id}");
    }
    assert!(crate::menus::is_enabled(&app, "select.isolateLayers"));
    app.session.execute("select.deselectLayers", json!({})).unwrap();
    app.run("select.rect", json!({"x":4,"y":6,"width":6,"height":8})).unwrap();
    app.run("select.saveSelection", json!({"name":"Keep"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert!(crate::menus::is_enabled(&app, "select.loadSelection"));
    assert!(super::refusal(&app, "select.loadSelection", &json!({})).is_none());
}
