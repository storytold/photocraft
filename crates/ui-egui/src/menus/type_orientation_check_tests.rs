use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn orientation_checks_the_top_selected_type_layer_in_either_click_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    let [bottom, top] = ["Bottom", "Top"].map(|text| {
        app.run("type.create", json!({"text": text, "size": 12})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    app.run("type.orientation.vertical", json!({"layer": top.0})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.unwrap();

    for (first, last) in [(bottom, top), (top, bottom), (top, pixel)] {
        let state = app.session.active_mut().unwrap();
        state.set_active_layer(Some(last));
        *state.selection_mut() = vec![first, last];
        assert_eq!(super::checked(&app, "type.orientation.vertical"), Some(true));
        assert_eq!(super::checked(&app, "type.orientation.horizontal"), Some(false));
    }
}
