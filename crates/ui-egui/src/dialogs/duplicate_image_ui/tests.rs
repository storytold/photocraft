use craft::ui::dialog::DialogId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::new_layer_ui::testing::{set, top};

fn app_with(layers: usize) -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "name": "oracle"})).unwrap();
    for i in 1..layers {
        s.execute("layer.new.layer", json!({"name": format!("L{i}")})).unwrap();
    }
    PhotocraftApp::new(s, crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "image.duplicate", params)
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    invoke(app, json!({})).unwrap();
    top(app)
}

fn confirm(app: &mut PhotocraftApp, dialog: DialogId) -> Result<(), String> {
    let ctx = app.ctx().clone();
    let answered = crate::dialogs::confirm(app, &ctx, dialog);
    for _ in 0..2 {
        crate::dialogs::testing::show(app);
    }
    answered
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

#[test]
fn the_menu_opens_the_dialog_and_nothing_is_copied_until_ok() {
    let mut app = app_with(2);
    open(&mut app);
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn ok_copies_under_the_typed_name_verbatim_even_when_it_is_taken() {
    let mut app = app_with(2);
    let dialog = open(&mut app);
    set(&mut app, dialog, "name", json!("oracle")).unwrap();
    confirm(&mut app, dialog).unwrap();
    assert_eq!(names(&app), ["oracle", "oracle"]);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 2, "all layers by default");
}

#[test]
fn an_empty_name_is_named_like_a_new_document() {
    let mut app = app_with(2);
    let dialog = open(&mut app);
    set(&mut app, dialog, "name", json!("")).unwrap();
    confirm(&mut app, dialog).unwrap();
    let copy = names(&app).pop().unwrap();
    assert!(copy.starts_with("Untitled-"), "{copy}");
}

#[test]
fn the_merged_option_flattens_the_copy_and_is_off_on_every_opening() {
    let mut app = app_with(3);
    let dialog = open(&mut app);
    set(&mut app, dialog, "mergedOnly", json!(true)).unwrap();
    confirm(&mut app, dialog).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layer_count(), 1);
    app.session.set_active(0);
    let dialog = open(&mut app);
    confirm(&mut app, dialog).unwrap();
    assert!(app.session.active().unwrap().doc.layer_count() > 1, "the checkbox opened off again");
}

#[test]
fn a_single_layer_document_cannot_ask_for_merged_layers_only() {
    let mut app = app_with(1);
    let dialog = open(&mut app);
    // The greyed checkbox takes no input; either the set is refused or OK ignores it.
    let _ = set(&mut app, dialog, "mergedOnly", json!(true));
    confirm(&mut app, dialog).unwrap();
    assert_eq!(app.session.documents().len(), 2);
}

#[test]
fn escape_makes_nothing() {
    let mut app = app_with(2);
    let dialog = open(&mut app);
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(app.session.documents().len(), 1);
}

#[test]
fn a_request_with_params_and_alt_still_duplicate_at_once() {
    let mut app = app_with(2);
    invoke(&mut app, json!({"name": "Direct"})).unwrap();
    assert_eq!(names(&app), ["oracle", "Direct"]);
    assert!(app.framework.dialogs.stack().top().is_none(), "no dialog opened");
}

#[test]
fn a_changed_document_refuses_ok_and_keeps_the_dialog() {
    let mut app = app_with(2);
    let dialog = open(&mut app);
    app.session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert!(confirm(&mut app, dialog).is_err());
    assert!(app.framework.dialogs.stack().contains(dialog));
}

/// The held OK is accepted in one pass and the dialog closes in the next: a document that became active in between is
/// not copied.
#[test]
fn a_document_that_became_active_after_the_ok_was_accepted_is_not_copied() {
    let mut app = app_with(2);
    let dialog = open(&mut app);
    let ctx = app.ctx().clone();
    assert!(!app.framework.dialogs.confirm_by_id(&ctx, dialog), "the OK is held");
    crate::dialogs::take_results(&mut app, &ctx);
    app.session.execute("file.new", json!({"width": 8, "height": 8, "name": "other"})).unwrap();
    app.framework.dialogs.confirm_by_id(&ctx, dialog);
    crate::dialogs::take_results(&mut app, &ctx);
    assert_eq!(names(&app), ["oracle", "other"], "nothing was copied");
}

/// An action step's `image.duplicate` dialog is the generic schema dialog under the same key, which captured no
/// document: its OK must not be refused as "the active document changed" but go the generic way (#14588).
#[test]
fn an_action_steps_schema_dialog_is_not_refused_for_a_missing_document() {
    let mut app = app_with(2);
    let dialog = crate::dialogs::filter_dialog::open(&mut app, "image.duplicate").unwrap();
    confirm(&mut app, dialog).expect("the generic dialog accepts its settings");
    assert_eq!(app.session.documents().len(), 2, "the generic path duplicated the document");
}
