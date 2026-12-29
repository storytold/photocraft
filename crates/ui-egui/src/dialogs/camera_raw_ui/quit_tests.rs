//! Quitting while RAW Develop holds changes to raws being opened: they are in no document yet, so the unsaved-changes
//! question does not cover them.

use craft::ui::shell::embed::CloseDecision;
use serde_json::{Value, json};

use super::{PhotocraftApp, filmstrip, menu};
use crate::discard_ui::close_decision;

/// Two raws in the filmstrip, the first shown.
fn two_raws() -> Box<PhotocraftApp> {
    let (mut app, dng) = super::tests::raw_app();
    app.open_bytes("one.dng", &dng).unwrap();
    app.open_bytes("two.dng", &dng).unwrap();
    let ctx = app.ctx().clone();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app
}

/// Applies `fields` to the workspace, then frames for its events.
fn set(app: &mut PhotocraftApp, fields: Value) {
    let ctx = app.ctx().clone();
    menu(app, &ctx, "filter.cameraRaw", &json!({"ui": {"set": fields}})).unwrap().unwrap();
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
}

fn quits(app: &mut PhotocraftApp) -> bool {
    matches!(close_decision(app), CloseDecision::Close)
}

#[test]
fn quitting_with_raws_nobody_changed_goes_through() {
    let mut app = two_raws();
    assert!(!app.has_unsaved_work() && quits(&mut app));
}

#[test]
fn quitting_waits_for_changes_to_any_raw_of_the_filmstrip() {
    for (what, fields) in [
        ("a setting", json!({"contrast": 20})),
        ("the demosaic", json!({"demosaic": "bilinear"})),
        ("a rating", json!({"rating": 3})),
        ("a mark for deletion", json!({"markedForDeletion": true})),
    ] {
        let mut app = two_raws();
        set(&mut app, fields);
        set(&mut app, json!({"show": 1}));
        assert!(app.has_unsaved_work(), "{what} on a raw not shown any more");
        assert!(!quits(&mut app), "{what}");
        assert!(app.raw.is_some() && app.discard.is_none(), "{what}: RAW Develop stays, without the question about documents");
        assert!(app.ui.status_error && !app.ui.status.is_empty(), "{what}: the user is told");
        // The other ways of quitting come through the command.
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "file.exit", json!({})).unwrap();
        assert!(!app.allow_close, "{what}");
    }
}

#[test]
fn quitting_goes_through_after_the_change_was_taken_back_or_cancelled() {
    let mut app = two_raws();
    set(&mut app, json!({"contrast": 20}));
    set(&mut app, json!({"undo": true}));
    assert!(quits(&mut app), "undone");

    set(&mut app, json!({"contrast": 20}));
    assert!(!quits(&mut app));
    let ctx = app.ctx().clone();
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"cancel": true}})).unwrap().unwrap();
    assert!(app.raw.is_none() && quits(&mut app), "cancelled");
}

#[test]
fn a_window_that_cannot_draw_any_more_still_quits() {
    let mut app = two_raws();
    set(&mut app, json!({"contrast": 20}));
    app.window_lost = true;
    assert!(quits(&mut app));
}

#[test]
fn a_demosaic_chosen_back_after_showing_another_raw_is_no_change() {
    let mut app = two_raws();
    let opened_with = crate::camera_raw_ui::describe(&app)["demosaic"].clone();
    set(&mut app, json!({"demosaic": "bilinear"}));
    set(&mut app, json!({"show": 1}));
    set(&mut app, json!({"show": 0}));
    assert!(!quits(&mut app), "still another demosaic");
    set(&mut app, json!({"demosaic": opened_with}));
    assert!(!app.has_unsaved_work() && quits(&mut app), "the demosaic it was opened with again");
}
