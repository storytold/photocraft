//! #14172: Edit > Check Spelling... chosen from the menu in a document without type layers is
//! enabled and opens nothing: no dialog, no message, no history state. With no document open the
//! item is greyed.

use craft::text::ui::spelling::CheckSpellingDialog;
use serde_json::json;

use crate::PhotocraftApp;

/// A white document with an empty layer on top.
fn add_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Empty"})).unwrap();
}

/// An app with [`add_document`]'s document open, or none.
pub(super) fn app(doc: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if doc {
        add_document(&mut app);
    }
    app.sync_views();
    app
}

/// Whether Edit > Check Spelling... is enabled in the menu.
pub(super) fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::is_enabled(app, "edit.checkSpelling")
}

/// Chooses Edit > Check Spelling... as the menu does.
pub(super) fn choose(app: &mut PhotocraftApp) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.checkSpelling", json!({}))
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn check_spelling_needs_a_document_and_opens_nothing_without_type_layers() {
    let mut app = app(false);
    assert!(!enabled(&app), "greyed without a document");
    add_document(&mut app);
    let before = history(&app);
    assert!(enabled(&app), "Check Spelling... is enabled without type layers");
    choose(&mut app).unwrap();
    assert!(app.ui.type_panels.spell.is_none(), "no Check Spelling dialog");
    assert!(app.framework.dialogs.is_empty(), "no dialog at all");
    assert!(app.ui.status.is_empty() && !app.ui.status_error, "no message: {:?}", app.ui.status);
    assert_eq!(history(&app), before, "no history state");
}

/// Lock All on the only type layer: the locked layer prompt (#14175) comes before the dialog, and Skip ends with
/// nothing listed: only "Spell check complete." (#14178).
#[test]
fn check_spelling_with_only_a_lock_all_type_layer_asks_about_it_first() {
    let mut app = app(true);
    let id = app.run("type.create", json!({"x": 10, "y": 60, "text": "Teh end"})).unwrap()["layer"].clone();
    app.run("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
    assert!(enabled(&app), "Check Spelling... is enabled");
    choose(&mut app).unwrap();
    assert!(app.ui.type_panels.spell.is_some(), "Check Spelling runs");
    assert!(!app.framework.dialogs.is_open::<CheckSpellingDialog>(), "the prompt comes first");
    assert!(crate::dialogs::alerts::prompt_tagged::<super::spelling::SpellAsk>(&app).is_some(), "the locked layer prompt");
}
