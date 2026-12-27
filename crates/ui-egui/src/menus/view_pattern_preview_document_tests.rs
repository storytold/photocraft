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
