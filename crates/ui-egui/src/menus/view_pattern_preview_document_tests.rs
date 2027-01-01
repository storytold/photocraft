//! #32397: View › Pattern Preview belongs to each open document. A new document starts with the active one's.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::view_cmds::{TILE_BOUNDS, checked, doc_instance};

const PATTERN_PREVIEW: &str = "view.patternPreview";

fn menu(app: &mut PhotocraftApp, id: &str) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap()
}

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
}

/// What each open document draws, in tab order. The active one's is what the menu checks and automation reports.
fn shown(app: &PhotocraftApp) -> Vec<bool> {
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let on: Vec<bool> = ids.iter().map(|id| app.ui.view.pattern_preview_of(Some(*id))).collect();
    let active = on[app.session.active_index().unwrap()];
    assert_eq!(checked(app, PATTERN_PREVIEW), Some(active), "{on:?}");
    assert_eq!(crate::control::inspect(app, app.ctx())["view"]["pattern_preview"], json!(active), "{on:?}");
    // The original's outline goes with the copies around it.
    let outlined: Vec<bool> = ids.iter().map(|id| app.ui.view.shows_tile_bounds(doc_instance(app, *id).unwrap())).collect();
    assert_eq!(outlined, on);
    on
}

#[test]
fn a_toggle_changes_only_the_active_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    assert_eq!(shown(&app), [true, true], "a new document starts with the active one's");

    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [true, false]);
    // No frame in between, as within one automation batch.
    app.session.set_active(0);
    assert_eq!(shown(&app), [true, false]);
    app.sync_views();
    assert_eq!(shown(&app), [true, false]);

    menu(&mut app, PATTERN_PREVIEW);
    menu(&mut app, "window.document.1");
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [false, true]);
}

#[test]
fn turning_it_on_leaves_the_tile_bounds_of_other_documents_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    menu(&mut app, TILE_BOUNDS);
    menu(&mut app, "window.document.0");
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(checked(&app, TILE_BOUNDS), Some(true));
    menu(&mut app, "window.document.1");
    assert_eq!(checked(&app, TILE_BOUNDS), Some(false));
}

/// No frame runs between the steps, as when a script clicks a document's Window entry and opens a file next.
#[test]
fn a_document_opened_right_after_a_switch_starts_with_the_document_switched_to() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    menu(&mut app, "window.document.0");
    app.session.add_document(
        photocraft_doc::Document::new("opened", photocraft_geom::Size::new(8, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8),
        None,
    );
    app.sync_views();
    assert_eq!(shown(&app), [true, false, true]);
}

/// A click on a document's tab, then a file opened in the same pass with no frame in between.
#[test]
fn a_document_opened_right_after_a_tab_click_starts_with_the_document_clicked() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [true, false]);
    let first = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
    crate::canvas::document_windows::activate_view(&mut app, first);
    app.session.add_document(
        photocraft_doc::Document::new("opened", photocraft_geom::Size::new(8, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8),
        None,
    );
    app.sync_views();
    assert_eq!(shown(&app), [true, false, true]);
}

#[test]
fn a_document_reopened_under_a_closed_ones_id_starts_with_the_active_documents() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    let copy = (*app.session.documents()[0].doc).clone();
    drop(app.session.close(0));
    app.session.add_document(copy, None);
    app.sync_views();
    assert_eq!(shown(&app), [false, false]);
}

/// Both documents close in one command, so no sync sees the inactive one missing while another is open.
#[test]
fn a_document_reopened_after_every_document_closed_starts_with_the_last_active_ones() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [true, false]);
    let copy = (*app.session.documents()[0].doc).clone();
    drop(app.session.close(1));
    drop(app.session.close(0));
    // The leading sync of the command that opens the file, with no document open.
    crate::view_cmds::sync_snap_to(&mut app);
    app.session.add_document(copy, None);
    assert_eq!(shown(&app), [false]);
}

#[test]
fn undo_and_redo_switch_pattern_preview_and_canvas_follows() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    new_document(&mut app);
    assert_eq!(shown(&app), [false, false]);

    let initial = app.session.active().unwrap().history.past_len();
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [false, true]);
    assert_eq!(app.session.active().unwrap().history.past_len(), initial + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Pattern Preview"));

    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [false, false]);
    assert_eq!(app.session.active().unwrap().history.past_len(), initial + 2);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Pattern Preview"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&app), [false, true], "undoing off brings Pattern Preview back on");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&app), [false, false], "undoing on turns Pattern Preview off");

    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(shown(&app), [false, true], "redoing on turns Pattern Preview back on");

    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(shown(&app), [false, false], "redoing off turns Pattern Preview back off");
}

#[test]
fn closing_documents_separately_remembers_surviving_documents_pattern_preview() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    new_document(&mut app);
    menu(&mut app, PATTERN_PREVIEW);
    assert_eq!(shown(&app), [true, false]);

    drop(app.session.close(1));
    crate::view_cmds::sync_snap_to(&mut app);
    assert_eq!(shown(&app), [true]);

    drop(app.session.close(0));
    crate::view_cmds::sync_snap_to(&mut app);
    assert!(app.ui.view.pattern_preview);

    new_document(&mut app);
    assert_eq!(shown(&app), [true]);
}

#[test]
fn cancelling_free_transform_copy_after_pattern_preview_attempt_removes_copy() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#cc4422"})).unwrap();
    let layers_before = app.session.active().unwrap().doc.layers.len();

    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransformCopy", json!({})).unwrap();
    assert!(app.ui.transform.is_some());
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers_before + 1);

    let err = crate::menus::invoke(&mut app, &ctx, PATTERN_PREVIEW, json!({})).unwrap_err();
    assert!(err.contains("transform"), "{err}");
    assert!(!app.session.active().unwrap().pattern_preview());

    crate::transform_tool::cancel(&mut app);
    assert!(app.ui.transform.is_none());
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers_before);
}
