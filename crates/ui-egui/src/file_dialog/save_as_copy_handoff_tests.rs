//! #26064: Save As offers a Save a Copy… button and a note on where the other file types are. The button ends Save As
//! and opens Save a Copy on the name and type typed in Save As; Cancel there ends both and leaves the document as it
//! was. The requests and the press are read from a scripted file service, so no dialog opens.

use std::sync::Arc;

use craft::host::{PickRequest, Picked, PickedAction, ScriptedFiles};
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

/// An app with an untitled document, over a file service that keeps its dialogs open.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files)
}

fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a dialog was asked")
}

fn invoke(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, command, json!({})).unwrap();
}

/// A file type Save As lists other than the default PSD, as (index in the request's filters, its extension).
fn other_type(request: &PickRequest) -> (usize, String) {
    request
        .filters
        .iter()
        .enumerate()
        .find_map(|(at, filter)| filter.extensions.first().filter(|ext| matches!(ext.as_str(), "psb" | "tif" | "tiff")).map(|ext| (at, ext.clone())))
        .expect("Save As lists a large document or TIFF type")
}

/// What a test checks the document by: its path, name and history length.
fn document(app: &PhotocraftApp) -> (Option<String>, String, usize) {
    let st = app.session.active().unwrap();
    (st.path.clone(), st.doc.name.clone(), st.history.past_len())
}

#[test]
fn save_as_offers_save_a_copy_and_a_note_naming_it_and_its_shortcut() {
    let (mut app, files) = app();
    invoke(&mut app, "file.saveAs");
    let save_as = last_request(&files);
    assert_eq!(save_as.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), [tl!("Save a Copy…")], "one button of our own");
    let note = save_as.info.clone().expect("Save As carries the note");
    assert!(note.contains(tl!("Save a Copy").as_ref()), "{note}");
    let shortcut = crate::shortcuts::shortcut_label(&app, "file.saveACopy").expect("Save a Copy has a shortcut");
    assert!(note.contains(&shortcut), "the note names the shortcut: {note}");
    assert!(!note.contains("http"), "no online help link: {note}");
    files.answer(Picked::Cancelled).expect("Save As is open");
    app.poll_file_dialog();

    invoke(&mut app, "file.saveACopy");
    let copy = last_request(&files);
    assert!(copy.actions.is_empty() && copy.info.is_none(), "Save a Copy itself has neither");
}

#[test]
fn the_button_opens_save_a_copy_with_the_typed_name_and_type_and_its_cancel_ends_both() {
    let (mut app, files) = app();
    let before = document(&app);
    invoke(&mut app, "file.saveAs");
    let (at, ext) = other_type(&last_request(&files));
    files.press_action(PickedAction::new(0, "saveas-test", Some(at))).expect("Save As is open");
    app.poll_file_dialog();

    let copy = last_request(&files);
    assert_eq!(copy.title.as_deref(), Some(tl!("Save a Copy").as_ref()), "Save a Copy opened in place of Save As");
    let expected = format!("saveas-test.{ext}");
    assert!(copy.file_name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(&expected)), "{:?}, wanted {expected}", copy.file_name);
    assert_eq!(document(&app), before, "Save As saved nothing");

    let asked = files.requests().len();
    files.answer(Picked::Cancelled).expect("Save a Copy is open");
    app.poll_file_dialog();
    assert!(!app.file_dialog_open(), "Save As does not come back");
    assert_eq!(files.requests().len(), asked, "no other dialog was asked");
    assert_eq!(document(&app), before, "the document is as it was");
}

#[test]
fn a_typed_name_with_its_own_extension_is_handed_over_as_typed() {
    let (mut app, files) = app();
    invoke(&mut app, "file.saveAs");
    let (at, ext) = other_type(&last_request(&files));
    let typed = format!("saveas-test.{ext}");
    files.press_action(PickedAction::new(0, typed.clone(), Some(at))).expect("Save As is open");
    app.poll_file_dialog();
    let copy = last_request(&files);
    assert!(copy.file_name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(&typed)), "{:?}", copy.file_name);
}

#[test]
fn a_plain_cancel_in_save_as_opens_nothing() {
    let (mut app, files) = app();
    invoke(&mut app, "file.saveAs");
    let asked = files.requests().len();
    files.answer(Picked::Cancelled).expect("Save As is open");
    app.poll_file_dialog();
    assert!(!app.file_dialog_open());
    assert_eq!(files.requests().len(), asked, "Cancel without the button opens no Save a Copy");
}
