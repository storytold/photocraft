//! #31918: confirming a recorded Shape Blur step during playback is the last OK of the dialog, as it is for the other
//! filters, although the step's editor opens on the step's own values.

use super::*;
use craft::automation::actions::ActionStep;
use craft::ui::dialog::DialogId;

use crate::shape_blur_dialog_ok_tests::COMMAND;

/// The radius and the shape that the dialog `id` sends.
fn sent(app: &PhotocraftApp, id: DialogId) -> (Option<f64>, Option<String>) {
    let dialog = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).expect("the dialog is open");
    let sent = crate::filter_dialog::command_params(COMMAND, dialog.fields());
    (sent.get("radius").and_then(Value::as_f64), sent.get("shape").and_then(Value::as_str).map(str::to_owned))
}

/// Opens the editor of the recorded step `stored` as a playing action does, and confirms it.
fn confirm_step(app: &mut PhotocraftApp, stored: &Value) {
    let editor = open_recorded_editor(app, COMMAND, stored).unwrap();
    let token = app.paused_playbacks.pause("Blur".into(), 1, app.session.authorize);
    app.paused_playbacks.paused.get_mut(&token).expect("the paused playback").dialog = Some(editor);
    crate::dialogs::testing::show(app);
    crate::dialogs::testing::confirm(app, editor).unwrap();
}

/// What the dialog of the menu opens on; it is cancelled again.
fn menu_dialog(app: &mut PhotocraftApp) -> (Option<f64>, Option<String>) {
    let id = crate::filter_dialog::open(app, COMMAND).unwrap();
    crate::dialogs::testing::show(app);
    let opened = sent(app, id);
    crate::dialogs::testing::cancel(app, id).unwrap();
    opened
}

#[test]
fn confirming_a_recorded_shape_blur_step_is_the_last_ok() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 40, "height": 30, "background": "#000000"})).unwrap();
    app.run("shape.presets.new", json!({"name": "Wedge", "id": "test-wedge", "path": "M 0 0 L 90 0 L 0 40 Z"})).unwrap();
    app.session.actions_mut().list.push(Action::new("Blur", vec![ActionStep::new(COMMAND, json!({"radius": 30, "shape": "star"}))])).unwrap();

    confirm_step(&mut app, &json!({"radius": 12, "shape": "heart"}));
    assert_eq!(menu_dialog(&mut app), (Some(12.0), Some("heart".into())), "a built-in shape");

    confirm_step(&mut app, &json!({"radius": 30, "shape": "star"}));
    assert_eq!(menu_dialog(&mut app), (Some(30.0), Some("star".into())), "the later step replaces it");

    // A library shape is kept too (#31908).
    confirm_step(&mut app, &json!({"radius": 8, "shapeId": "test-wedge", "shapeName": "Wedge"}));
    assert_eq!(menu_dialog(&mut app), (Some(8.0), None), "a library shape");
    let id = crate::filter_dialog::open(&mut app, COMMAND).unwrap();
    crate::dialogs::testing::show(&mut app);
    let dialog = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).expect("the dialog is open");
    assert_eq!(crate::filter_dialog::command_params(COMMAND, dialog.fields())["shapeName"], "Wedge");
}
