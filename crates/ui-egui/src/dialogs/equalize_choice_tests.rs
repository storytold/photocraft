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
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(ENTIRE)).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), json!(SELECTED), "Cancel neither stores nor clears a choice");
}

/// A smart object opens the dialog on the selected area (a script can still open it there), but Equalize is greyed on a
/// smart object (#30386): OK with the entire image is refused with the dialog still open and nothing remembered, and
/// so is OK with the selected area.
#[test]
fn a_smart_object_opens_on_the_choice_it_can_run() {
    let mut app = setup();
    let ctx = app.ctx().clone();
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(SELECTED)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    let filters = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
            photocraft_doc::LayerContent::Smart(sm) => sm.smart_filters.len(),
            _ => panic!("not a smart object"),
        }
    };
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(ENTIRE)).unwrap();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "the entire image is refused");
    assert_eq!(shown(&app, id), json!(ENTIRE), "the dialog stays open to choose again");
    assert_eq!(filters(&app), 0);
    let last = app.ctx().data(|d| d.get_temp::<bool>(last_choice_id()));
    assert_eq!(last, Some(true), "a refused choice is not remembered");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    // The entire image was the last choice on a pixel layer.
    app.ctx().data_mut(|d| d.insert_temp(last_choice_id(), false));
    let id = open(&mut app);
    assert_eq!(shown(&app, id), json!(SELECTED));
    app.ui.status_error = false;
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    assert_eq!(filters(&app), 0, "the selected area is refused too: nothing is recorded");
    assert!(app.ui.status_error, "and the refusal is reported: {}", app.ui.status);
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
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, KEY, json!(ENTIRE)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let id = open_step(&mut app, &json!({}));
    assert_eq!(shown(&app, id), json!(SELECTED), "a step without the key uses the command's default");
}

#[test]
fn ok_over_the_control_channel_is_remembered() {
    use crate::control::{ControlRequest, Reply, handle};
    let mut app = setup();
    // The control channel's context need not be the app's own.
    let ctx = egui::Context::default();
    let call = |app: &mut PhotocraftApp, method: &str, params: Value| {
        let (req, _rx) = ControlRequest::new(method, params);
        match handle(app, &ctx, &req) {
            Reply::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    call(&mut app, "ui.menu.invoke", json!({"id": COMMAND}));
    assert_eq!(call(&mut app, "ui.dialog.set", json!({"dialog": "top", "field": KEY, "value": SELECTED}))["ok"], true);
    assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}))["ok"], true);
    assert!(gray(&app, 1, 1) < 0.05, "OK equalized");
    app.run("edit.undo", json!({})).unwrap();
    let id = open(&mut app);
    assert_eq!(shown(&app, id), json!(SELECTED));
}

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The whole app drawing frames, with a selection on a partly filled layer.
fn harness() -> H {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 15})).unwrap();
        app.run("edit.fill", json!({"color": [0.4, 0.4, 0.4]})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

fn checked(h: &H, label: &str) -> bool {
    use egui_kittest::kittest::{NodeT, Queryable};
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn label(choice: &str) -> &'static str {
    if choice == SELECTED { "Equalize Selected Area Only" } else { "Equalize Entire Image Based On Selected Area" }
}

/// The drawn dialog, not only its values: the first opening shows the entire image checked, a value set by automation
/// is drawn, a click on a choice and OK reopen it with that choice checked.
#[test]
fn the_drawn_dialog_shows_the_remembered_choice() {
    use egui_kittest::kittest::Queryable;
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(4);
    assert!(checked(&h, label(ENTIRE)) && !checked(&h, label(SELECTED)), "the first opening");
    let id = crate::new_layer_ui::testing::top(h.state());
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, KEY, json!(SELECTED)).unwrap();
    h.run_steps(3);
    assert!(checked(&h, label(SELECTED)) && !checked(&h, label(ENTIRE)), "drawn after automation set it");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    for choice in [SELECTED, ENTIRE] {
        crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
        h.run_steps(4);
        let id = crate::new_layer_ui::testing::top(h.state());
        h.get_by_role_and_label(egui::accesskit::Role::RadioButton, label(choice)).click();
        h.run_steps(3);
        assert_eq!(shown(h.state(), id), json!(choice), "the click sets the value");
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(4);
        crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
        h.run_steps(4);
        let id = crate::new_layer_ui::testing::top(h.state());
        assert_eq!(shown(h.state(), id), json!(choice), "fields after OK with {choice}");
        assert!(checked(&h, label(choice)), "drawn after OK with {choice}");
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        h.run_steps(3);
    }
}
