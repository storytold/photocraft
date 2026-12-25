//! #30381: the Equalize dialog opens on Entire Image Based On Selected Area the first time in an app
//! run, then on the choice of the last OK; the command's own default and Action steps are unchanged.

use serde_json::{Value, json};

use super::*;

/// A 40 × 30 layer: the top half at 0.4 gray, the bottom half at 0.5, with the left half selected.
fn setup() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 15})).unwrap();
    app.run("edit.fill", json!({"color": [0.4, 0.4, 0.4]})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 15, "width": 40, "height": 15})).unwrap();
    app.run("edit.fill", json!({"color": [0.5, 0.5, 0.5]})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    app
}

fn gray(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)[0]
}

/// The choice the open dialog `id` shows, as `ui.dialog` reads it over automation.
fn shown(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap_or(Value::Null)[KEY].clone()
}

#[test]
fn the_first_opening_is_on_the_entire_image() {
    let mut app = setup();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), json!(ENTIRE));
}

#[test]
fn ok_with_each_choice_reopens_on_it() {
    let mut app = setup();
    let ctx = app.ctx().clone();
    for choice in [SELECTED, ENTIRE, SELECTED] {
        let id = open(&mut app);
        app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(choice)).unwrap();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        let id = open(&mut app);
        assert_eq!(shown(&app, id), json!(choice), "after OK with {choice}");
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    }
}

#[test]
fn cancel_keeps_the_last_ok_choice() {
    let mut app = setup();
    let ctx = app.ctx().clone();
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(SELECTED)).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), json!(ENTIRE), "Cancel remembers nothing");
}

#[test]
fn the_command_default_is_still_selected_area_only() {
    let mut app = setup();
    app.run(COMMAND, json!({})).unwrap();
    assert!(gray(&app, 1, 1) < 0.05, "inside the selection is equalized");
    assert!((gray(&app, 30, 1) - 0.4).abs() < 0.01 && (gray(&app, 30, 20) - 0.5).abs() < 0.01, "outside it is untouched");
}

#[test]
fn an_action_step_opens_on_its_own_choice() {
    let mut app = setup();
    let ctx = app.ctx().clone();
    // A hand-run OK with Selected Area Only must not leak into steps that recorded the entire image, and back.
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(SELECTED)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let id = open_step(&mut app, &json!({ KEY: false }));
    assert_eq!(shown(&app, id), json!(ENTIRE));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let id = open_step(&mut app, &json!({}));
    assert_eq!(shown(&app, id), json!(SELECTED), "a step without the key uses the command's default");
}
