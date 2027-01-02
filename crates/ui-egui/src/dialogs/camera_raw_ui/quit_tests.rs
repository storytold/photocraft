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

#[test]
fn quitting_waits_for_changes_of_a_raw_that_waits_for_the_next_dialog() {
    // Its Open failed while other raws still load: it is in the filmstrip with its changes, and no dialog shows it yet.
    let (mut app, dng) = super::tests::raw_app();
    app.open_bytes("one.dng", &dng).unwrap();
    assert!(!app.has_unsaved_work() && quits(&mut app), "nothing changed");
    app.raw_shelf[0].raw.marks.rating = 3;
    assert!(!quits(&mut app), "a rating");
    app.raw_shelf[0].raw.marks.rating = 0;
    let mut edited = super::CameraRaw::default();
    edited.contrast = 20.0;
    app.raw_shelf[0].kept = Some((edited, Default::default()));
    assert!(app.has_unsaved_work() && !quits(&mut app), "a setting");
    assert!(app.ui.status_error && !app.ui.status.is_empty(), "the user is told");

    // Beside a dialog that got its tiles before.
    app.open_bytes("two.dng", &dng).unwrap();
    app.raw_shelf.swap(0, 1);
    let late = app.raw_shelf.pop().unwrap();
    let ctx = app.ctx().clone();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(quits(&mut app), "the dialog's own raw has no change");
    app.raw_shelf.push(late);
    app.raw_shelf[1].kept = None;
    app.raw_shelf[1].raw.marks.rating = 3;
    assert!(!quits(&mut app), "the raw after its tiles has one");
}

/// A raw whose Open can't develop it, and a document with unsaved changes: the develop runs. `edited`: its exposure was
/// changed in the dialog, not only read with it.
fn failing_open(edited: bool) -> Box<PhotocraftApp> {
    let (mut app, dng) = super::tests::raw_app();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.open_bytes("one.dng", &dng).unwrap();
    app.raw_shelf[0].raw.bytes = Some(std::sync::Arc::new(b"not a raw file".to_vec()));
    let ctx = app.ctx().clone();
    let mut settings = super::CameraRaw::default();
    settings.exposure = 1.0;
    app.raw_shelf[0].kept = Some((settings.clone(), if edited { Default::default() } else { settings }));
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    app.background_jobs = true;
    menu(&mut app, &ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    assert!(app.raw_shelf.is_empty() && app.raw_redevelop.len() == 1);
    app
}

fn develop_ends(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3000 {
        crate::jobs_ui::tick(app, &ctx);
        if app.raw_redevelop.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_shelf.first().is_some_and(|held| held.kept.is_some()), "it is back with its settings: {}", app.ui.status);
}

/// Don't Save for the document the question is about.
fn discard_the_document(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::discard_ui::take(app, &ctx);
    let id = crate::discard_ui::host_id(app).expect("the question shows");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!("dontSave")).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    crate::discard_ui::take(app, &ctx);
}

/// The question closes the unchanged documents before the one it asks about: a raw still being developed is none of them.
#[test]
fn cancelling_the_question_keeps_a_raw_that_is_being_developed() {
    let mut app = failing_open(true);
    assert!(!quits(&mut app) && app.discard.is_some());
    assert_eq!(app.session.documents().len(), 2, "the raw stays");
    let ctx = app.ctx().clone();
    crate::discard_ui::take(&mut app, &ctx);
    let id = crate::discard_ui::host_id(&app).expect("the question shows");
    assert!(app.framework.dialogs.cancel_by_id(&ctx, id));
    crate::discard_ui::take(&mut app, &ctx);
    assert!(app.discard.is_none() && !app.allow_close);
    develop_ends(&mut app);
}

#[test]
fn quitting_waits_for_a_raw_that_came_back_during_the_question_about_a_document() {
    let mut app = failing_open(true);
    assert!(!quits(&mut app) && app.discard.is_some(), "it asks about the document");
    develop_ends(&mut app);
    discard_the_document(&mut app);
    assert!(app.discard.is_none() && !app.allow_close, "the raw's settings are in no file");
    assert!(app.ui.status_error && app.ui.status.contains("RAW Develop"), "{}", app.ui.status);
}

/// Quitting was answered, and waits for a save to end: the raw comes back in that time.
#[test]
fn quitting_waits_for_a_raw_that_came_back_after_the_question() {
    let mut app = failing_open(true);
    assert!(!quits(&mut app));
    discard_the_document(&mut app);
    assert!(app.allow_close, "nothing to keep yet");
    app.jobs.close_after_saves = true;
    develop_ends(&mut app);
    assert!(!app.jobs.close_after_saves && !quits(&mut app));
}

/// A raw that comes back as it was opened has nothing to lose: the answered quit goes on.
#[test]
fn quitting_goes_on_when_an_unchanged_raw_comes_back() {
    let mut app = failing_open(false);
    assert!(!quits(&mut app));
    discard_the_document(&mut app);
    app.jobs.close_after_saves = true;
    let ctx = app.ctx().clone();
    // Not a whole tick, which ends the wait: no save runs here.
    for _ in 0..3000 {
        let ended = app.session.poll_jobs();
        for event in &ended {
            super::on_redevelop_event(&mut app, event);
        }
        if app.raw_redevelop.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.raw_shelf.len() == 1 && !app.has_unsaved_work());
    assert!(app.allow_close && app.jobs.close_after_saves);
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(quits(&mut app));
}
