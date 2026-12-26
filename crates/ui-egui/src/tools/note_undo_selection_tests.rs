//! #31274: undoing a note deletion brings the note back selected, with the panel showing it ("1 / 3"),
//! whether the note went with the panel's trash, the Delete key or without the alert. Undoing any other
//! step leaves the selection as it was.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::note_alerts::NoteQuestion;
use super::*;

/// The three notes' document positions, left to right.
const NOTES_AT: [[f64; 2]; 3] = [[10.0, 12.0], [30.0, 12.0], [50.0, 12.0]];

/// An 80 x 60 document with a second layer and three notes, the Note tool on and nothing selected.
fn app_with_notes() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    for (i, [x, y]) in NOTES_AT.into_iter().enumerate() {
        app.run("notes.add", json!({"x": x, "y": y, "text": format!("note {}", i + 1)})).unwrap();
    }
    app.ui.tool = Tool::Note;
    app.ui.analysis.note_selected = None;
    app
}

/// The Notes panel body in a harness over [`app_with_notes`].
fn panel_harness() -> Harness<'static, Box<PhotocraftApp>> {
    let app = app_with_notes();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            notes_panel::body(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h
}

fn notes(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.notes.len()
}

fn text(app: &PhotocraftApp, i: usize) -> String {
    app.session.active().unwrap().doc.notes[i].text.clone()
}

/// Answers the open "Delete this note?" with Yes.
fn confirm_delete(app: &mut PhotocraftApp) {
    let id = crate::dialogs::alerts::prompt_tagged::<NoteQuestion>(app).expect("the alert");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

#[test]
fn undoing_a_trash_deletion_selects_the_restored_note() {
    for i in 0..3 {
        let mut h = panel_harness();
        h.state_mut().ui.analysis.note_selected = Some(i);
        h.run_steps(3);
        h.get_by_label("Delete note").click();
        h.run_steps(3);
        confirm_delete(h.state_mut());
        h.run_steps(3);
        assert_eq!((notes(h.state()), h.state().ui.analysis.note_selected), (2, None), "note {}: deleted, nothing selected", i + 1);

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(3);
        let app = h.state();
        assert_eq!(notes(app), 3, "note {}: back", i + 1);
        assert_eq!(app.ui.analysis.note_selected, Some(i), "note {}: selected again", i + 1);
        assert_eq!(text(app, i), format!("note {}", i + 1), "the restored note is the one selected");
        let counter = format!("{} / 3", i + 1);
        assert!(h.query_by_label(&counter).is_some(), "the panel shows {counter}");
    }
}

#[test]
fn undoing_a_delete_key_deletion_selects_the_restored_note() {
    for (i, [x, y]) in NOTES_AT.into_iter().enumerate() {
        let mut app = app_with_notes();
        app.sync_views();
        crate::canvas::testing::frame(&mut app);
        // A click on the note selects it and focuses the canvas, where a Delete reaches the tool.
        let at = [x + 0.5, y + 1.0];
        crate::canvas::testing::move_to(&mut app, at, egui::Modifiers::NONE);
        crate::canvas::testing::press(&mut app, at, egui::Modifiers::NONE);
        crate::canvas::testing::release(&mut app, at, egui::Modifiers::NONE);
        assert_eq!(app.ui.analysis.note_selected, Some(i), "the click selected note {}", i + 1);
        crate::canvas::testing::frame(&mut app);
        crate::canvas::testing::key(&mut app, egui::Key::Delete, egui::Modifiers::NONE);
        confirm_delete(&mut app);
        assert_eq!((notes(&app), app.ui.analysis.note_selected), (2, None), "note {}: deleted, nothing selected", i + 1);

        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(notes(&app), 3);
        assert_eq!(app.ui.analysis.note_selected, Some(i), "note {}: selected again", i + 1);
        assert_eq!(text(&app, i), format!("note {}", i + 1));
    }
}

#[test]
fn undoing_a_deletion_without_the_alert_selects_the_restored_note() {
    let mut app = app_with_notes();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(note_alerts::DELETE_NOTE_PREF.into(), json!({"skip": true}));
    });
    app.ui.analysis.note_selected = Some(1);
    note_alerts::ask_delete_note(&mut app, 1);
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (2, None));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(1)));
}

#[test]
fn undoing_another_step_keeps_the_selection() {
    let mut app = app_with_notes();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(note_alerts::DELETE_NOTE_PREF.into(), json!({"skip": true}));
    });
    note_alerts::ask_delete_note(&mut app, 0);
    // Note 3 is now the second of two; a new layer, then its undo, leaves it selected.
    app.ui.analysis.note_selected = Some(1);
    app.run("layer.new.layer", json!({"name": "More ink"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.analysis.note_selected, Some(1), "an unrelated undo keeps the selection");
    // A note edit and its undo keep it too.
    app.run("notes.set", json!({"index": 0, "text": "changed"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.analysis.note_selected, Some(1));
    // The deletion's undo selects the restored note.
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(0)));
    // Nothing selected and an unrelated step undone: still nothing selected.
    app.ui.analysis.note_selected = None;
    app.run("layer.new.layer", json!({"name": "Again"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.analysis.note_selected, None);
}

#[test]
fn undoing_clear_all_selects_nothing() {
    let mut app = app_with_notes();
    app.ui.analysis.note_selected = Some(2);
    note_alerts::ask_clear_notes(&mut app);
    let id = crate::dialogs::alerts::prompt_tagged::<NoteQuestion>(&app).expect("the alert");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(notes(&app), 0);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, None), "as before: not measured");
}

#[test]
fn undoing_clear_all_after_an_undone_deletion_selects_nothing() {
    let mut app = app_with_notes();
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(note_alerts::DELETE_NOTE_PREF.into(), json!({"skip": true}));
    });
    // Down to one note, then the one-note state the deletion record describes.
    note_alerts::ask_delete_note(&mut app, 2);
    note_alerts::ask_delete_note(&mut app, 1);
    note_alerts::ask_delete_note(&mut app, 0);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (1, Some(0)));
    note_alerts::ask_clear_notes(&mut app);
    let id = crate::dialogs::alerts::prompt_tagged::<NoteQuestion>(&app).expect("the alert");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (0, None));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (1, None), "Clear All's undo selects nothing");
}

/// Deletes note `index` without the alert.
fn delete_quietly(app: &mut PhotocraftApp, index: usize) {
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(note_alerts::DELETE_NOTE_PREF.into(), json!({"skip": true}));
    });
    note_alerts::ask_delete_note(app, index);
}

#[test]
fn undoing_several_deletions_in_a_row_selects_nothing_after_the_first() {
    let mut app = app_with_notes();
    delete_quietly(&mut app, 0);
    delete_quietly(&mut app, 0);
    assert_eq!(notes(&app), 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (2, Some(0)), "the first undo selects the restored note");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, None), "the second, straight after, selects nothing");
    // Redo and undo again: the deletion is undone on its own, so its note is selected.
    app.run("edit.redo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(0)));
}

#[test]
fn undoing_a_step_named_like_the_deletion_keeps_the_selection() {
    let mut app = app_with_notes();
    delete_quietly(&mut app, 2);
    // A snapshot of the two notes, named like the deletion's History step.
    let snapshot = app.run("history.newSnapshot", json!({"name": "Delete Note"})).unwrap()["snapshot"].clone();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(2)));
    app.run("history.selectSnapshot", json!({"snapshot": snapshot})).unwrap();
    assert_eq!(notes(&app), 2);
    app.ui.analysis.note_selected = Some(0);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(0)), "the snapshot's undo is not the deletion's");
}

#[test]
fn legacy_undo_of_a_deletion_selects_the_restored_note() {
    let mut app = app_with_notes();
    app.session.edit_prefs(|prefs| prefs.legacy_undo_keys = true);
    delete_quietly(&mut app, 1);
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (2, None));
    app.run("edit.toggleLastState", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(1)));
}

#[test]
fn an_unrelated_undo_between_two_deletion_undos_does_not_suppress_the_selection() {
    let mut app = app_with_notes();
    delete_quietly(&mut app, 0);
    delete_quietly(&mut app, 0);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.analysis.note_selected, Some(0));
    app.run("layer.new.layer", json!({"name": "More ink"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(&app), app.ui.analysis.note_selected), (3, Some(0)), "the undo after the layer's selects the note again");
}

#[test]
fn picking_a_note_between_two_deletion_undos_does_not_suppress_the_selection() {
    let mut h = panel_harness();
    delete_quietly(h.state_mut(), 0);
    delete_quietly(h.state_mut(), 0);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    // Note 2 (index 0 of two) is selected; the arrows step to note 3 and back to it.
    h.run_steps(3);
    h.get_by_label("Next note").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_selected, Some(1));
    h.get_by_label("Previous note").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.analysis.note_selected, Some(0));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!((notes(h.state()), h.state().ui.analysis.note_selected), (3, Some(0)), "the picked note does not count as a run");
}

#[test]
fn closing_a_document_forgets_its_deletions() {
    let mut app = app_with_notes();
    delete_quietly(&mut app, 0);
    assert!(!app.ui.analysis.deleted_notes.is_empty());
    app.session.close(0);
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    assert!(app.ui.analysis.deleted_notes.is_empty(), "a reopened document's History must not meet the old records");
}
