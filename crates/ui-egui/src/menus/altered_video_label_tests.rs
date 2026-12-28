//! #30676: Layer › Video Layers reads Hide or Show Altered Video after the active video layer, and so does the history.

use serde_json::json;

use super::*;

const ALTERED: &str = "layer.videoLayers.showAlteredVideo";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app
}

/// The entry's label and state in the menu, which `ui.menu.list` must list the same way.
fn entry(app: &mut PhotocraftApp) -> (String, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == ALTERED).unwrap();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("the list replies at once") };
    let listed = answer["result"].as_array().unwrap().iter().find(|r| r["id"] == ALTERED).unwrap();
    assert_eq!((&listed["label"], &listed["enabled"]), (&json!(row.label), &json!(row.enabled)));
    (row.label, row.enabled)
}

fn last_step(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.entries().pop().unwrap()
}

#[test]
fn the_entry_and_the_history_say_what_the_command_does() {
    let mut app = app();
    assert_eq!(entry(&mut app), ("Hide Altered Video".into(), false), "no video layer is active");
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    for (label, next) in [("Hide Altered Video", "Show Altered Video"), ("Show Altered Video", "Hide Altered Video")] {
        assert_eq!(entry(&mut app), (label.into(), true));
        app.run(ALTERED, json!({})).unwrap();
        assert_eq!(last_step(&app), label);
        assert_eq!(entry(&mut app).0, next);
    }
}

#[test]
fn the_entry_follows_the_active_layer_and_undo() {
    let mut app = app();
    let mut add = || app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].clone();
    let (shown, hidden) = (add(), add());
    app.run(ALTERED, json!({})).unwrap();
    assert_eq!(entry(&mut app).0, "Show Altered Video");
    app.run("layer.select", json!({"layer": shown})).unwrap();
    assert_eq!(entry(&mut app).0, "Hide Altered Video");
    app.run("layer.select", json!({"layer": hidden})).unwrap();
    assert_eq!(entry(&mut app).0, "Show Altered Video");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(entry(&mut app).0, "Hide Altered Video");
}
