//! #16519: Place Scale Marker's OK on a document that already holds a marker asks "Remove existing scale markers?"
//! with Remove, Keep and Cancel. Remove leaves one marker group (the new one), Keep two, Cancel places nothing; one
//! Undo after Remove brings the original back. Without a marker OK places at once, as before.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::ExistingScaleMarker;
use crate::PhotocraftApp;
use photocraft_engine::analysis_cmds;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// The marker group ids of the active document.
fn groups(app: &PhotocraftApp) -> Vec<u64> {
    analysis_cmds::scale_marker_groups(&app.session.active().unwrap().doc).into_iter().map(|id| id.0).collect()
}

/// Image › Analysis › Place Scale Marker…, then OK with the dialog's values (one scale step = 5 mm = 20 px).
fn place_from_menu(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::menus::invoke(app, ctx, PLACE, json!({})).unwrap();
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().map(|d| d.id()).expect("the dialog is open");
    app.framework.dialogs.set_json_field(ctx, dialog, "length", json!(1)).unwrap();
    crate::dialogs::confirm(app, ctx, dialog).unwrap();
}

/// The open question: its id, message and buttons.
fn question(app: &PhotocraftApp) -> Option<(DialogId, String, Vec<String>)> {
    let id = crate::dialogs::alerts::prompt_tagged::<ExistingScaleMarker>(app)?;
    let prompt = app.framework.dialogs.get::<StandardPrompt>()?;
    let host = app.framework.host();
    Some((id, prompt.shown_message(host), prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect()))
}

/// Places a first marker (no question: there is none yet), then OK again, which asks.
fn second_ok(app: &mut PhotocraftApp, ctx: &egui::Context) -> (Vec<u64>, DialogId) {
    place_from_menu(app, ctx);
    assert!(question(app).is_none(), "no marker yet: OK places at once");
    let original = groups(app);
    assert_eq!(original.len(), 1);
    place_from_menu(app, ctx);
    let (id, message, buttons) = question(app).expect("the question is open");
    assert_eq!(message, "Remove existing scale markers?");
    assert_eq!(buttons, ["Remove", "Keep", "Cancel"]);
    assert_eq!(groups(app), original, "nothing is placed while it asks");
    (original, id)
}

#[test]
fn remove_leaves_one_new_marker_and_one_undo_restores_the_original() {
    let (mut app, ctx) = app();
    let (original, id) = second_ok(&mut app, &ctx);
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(question(&app).is_none());
    let after = groups(&app);
    assert_eq!(after.len(), 1, "one group after Remove");
    assert_ne!(after, original, "the new marker");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(groups(&app), original, "one Undo brings the original back");
}

#[test]
fn keep_leaves_two_markers_and_one_undo_leaves_the_original() {
    let (mut app, ctx) = app();
    let (original, id) = second_ok(&mut app, &ctx);
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("alternate")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(groups(&app).len(), 2, "two groups after Keep");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(groups(&app), original);
}

#[test]
fn cancel_places_nothing() {
    let (mut app, ctx) = app();
    let (original, id) = second_ok(&mut app, &ctx);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(question(&app).is_none());
    assert_eq!(groups(&app), original);
}

#[test]
fn a_command_with_params_does_not_ask_and_keeps_appending() {
    let (mut app, ctx) = app();
    crate::menus::invoke(&mut app, &ctx, PLACE, json!({"length": 5})).unwrap();
    crate::menus::invoke(&mut app, &ctx, PLACE, json!({"length": 5})).unwrap();
    assert!(question(&app).is_none());
    assert_eq!(groups(&app).len(), 2);
    crate::menus::invoke(&mut app, &ctx, PLACE, json!({"length": 5, "existing": "remove"})).unwrap();
    assert_eq!(groups(&app).len(), 1);
}

#[test]
fn a_scale_change_while_it_asks_places_nothing() {
    let (mut app, ctx) = app();
    let (original, id) = second_ok(&mut app, &ctx);
    // A control-channel call changes the units while the question is open: 5 mm would become 5 cm.
    app.run("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "cm"})).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(question(&app).is_none());
    assert_eq!(groups(&app), original, "nothing is placed under the new scale");
    assert!(app.ui.status_error, "the status line says why: {}", app.ui.status);
}
