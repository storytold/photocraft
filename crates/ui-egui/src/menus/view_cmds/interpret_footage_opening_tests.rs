//! #27132: Interpret Footage opens with the selected video layer's frame rate, not the rate last confirmed.

use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const INTERPRET: &str = "layer.videoLayers.interpretFootage";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    app
}

/// Opens Interpret Footage, after the frame that shows it: a hosted form loads its values when it first shows.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, INTERPRET, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    ctx.run_ui(Default::default(), |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
    id
}

fn shown(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap()["fps"].clone()
}

#[test]
fn the_form_shows_the_layers_rate_not_the_last_confirmed_one() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let id = open(&mut app);
    let own = shown(&app, id);
    app.framework.dialogs.set_json_field(&ctx, id, "fps", json!(12.0)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), own, "a second video layer keeps its own rate");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    app.run(INTERPRET, json!({"fps": 18.0})).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id).as_f64(), Some(18.0), "a rate set by a command shows");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();

    app.run("edit.undo", json!({})).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), own, "undo brings the earlier rate back into the form");
}
