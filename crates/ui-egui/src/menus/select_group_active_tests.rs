//! The group itself has no pixels. A saved channel is still a valid source (#31846).

use serde_json::json;

#[test]
fn a_group_greys_subject_sky_and_load_until_a_channel_is_saved() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let entries = ["select.subject", "select.sky", "select.loadSelection"];
    for id in entries {
        assert!(crate::menus::is_enabled(&app, id), "{id}");
    }
    app.run("layer.new.group", json!({})).unwrap();
    // #31846 explicitly greys Subject and Sky whenever the active layer is a group.
    for id in ["select.subject", "select.sky"] {
        assert!(!crate::menus::is_enabled(&app, id), "{id}");
        assert!(super::refusal(&app, id, &json!({})).unwrap().contains("inside the group"));
    }
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
    for id in entries {
        assert!(!crate::menus::is_enabled(&app, id), "{id}");
        assert!(super::refusal(&app, id, &json!({})).is_some(), "{id}");
    }
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for id in ["select.subject", "select.sky"] {
        assert!(super::refusal(&app, id, &json!({})).unwrap().contains("Leave Quick Mask first"));
    }
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    app.run("select.saveSelection", json!({"name": "Keep"})).unwrap();
    assert!(crate::menus::is_enabled(&app, "select.loadSelection"));
    assert!(super::refusal(&app, "select.loadSelection", &json!({})).is_none());
}
