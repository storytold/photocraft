//! #26064: Save As offers a Save a Copy… button and a note on where the other file types are. The button ends Save As
//! and opens Save a Copy on the name and type typed in Save As; Cancel there ends both and leaves the document as it
//! was. The requests and the press are read from a scripted file service, so no dialog opens.

use std::path::PathBuf;
use std::sync::Arc;

use craft::host::{PickRequest, Picked, PickedAction, ScriptedFiles};
use serde_json::json;

use crate::dialogs::discard_ui;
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

fn document(app: &PhotocraftApp) -> (Option<String>, String, usize, u64, bool) {
    let st = app.session.active().unwrap();
    (st.path.clone(), st.doc.name.clone(), st.history.past_len(), st.revision, st.is_dirty())
}

#[test]
fn save_as_offers_save_a_copy_and_a_note_naming_it_and_its_shortcut() {
    let (mut app, files) = app();
    invoke(&mut app, "file.saveAs");
    let save_as = last_request(&files);
    assert_eq!(save_as.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), [tl!("Save a Copy…")], "one button of our own");
    let note = save_as.info.clone().expect("Save As carries the note");
    assert!(note.contains(tl!("Save a Copy")), "{note}");
    let shortcut = crate::shortcuts::shortcut_label(&app, "file.saveACopy").expect("Save a Copy has a shortcut");
    assert!(note.contains(&shortcut), "the note names the shortcut: {note}");
    assert!(!note.contains("http"), "no online help link: {note}");
    files.answer(Picked::Cancelled).expect("Save As is open");
    app.poll_file_dialog();

    invoke(&mut app, "file.saveACopy");
    let copy = last_request(&files);
    assert!(copy.actions.is_empty() && copy.info.is_none(), "Save a Copy itself has neither");
    assert!(copy.filters.iter().any(|f| note.contains(&f.name) && !save_as.filters.iter().any(|listed| listed.name == f.name)), "{note}");
}

#[test]
fn no_extra_format_keeps_the_button_without_the_note() {
    let (mut app, files) = app();
    invoke(&mut app, "file.save");
    let full = last_request(&files);
    assert_eq!(full.filters.len(), super::filters::SAVE_FILTERS.len());
    assert_eq!(full.actions.len(), 1);
    assert!(full.info.is_none());
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();

    app.session.edit_prefs(|prefs| {
        let formats = &mut prefs.save_formats;
        (formats.enabled, formats.disabled) = std::mem::take(&mut formats.enabled).into_iter().partition(|id| matches!(id.as_str(), "psd" | "psb"));
    });
    invoke(&mut app, "file.saveAs");
    let restricted = last_request(&files);
    assert_eq!(restricted.filters.len(), 2);
    assert_eq!(restricted.actions.len(), 1);
    assert!(restricted.info.is_none());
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
fn the_copy_picker_keeps_the_selected_type_without_changing_the_original_file() {
    let (mut app, files) = app();
    let start = std::env::temp_dir().join("save-as");
    let original = start.join("original.psd");
    app.session.active_mut().unwrap().path = Some(original.to_string_lossy().into_owned());
    app.run("layer.new.layer", json!({"name": "Unsaved"})).unwrap();
    assert!(app.session.active().unwrap().is_dirty());
    let before = document(&app);
    let contents = app.session.active().unwrap().doc.clone();
    let absolute = std::env::temp_dir().join("elsewhere").join("scan.TiFF");
    for (selected, typed, expected) in [
        ("TIFF", PathBuf::from("sub.dir/art.v2.psd"), start.join("sub.dir/art.v2.tif")),
        ("TIFF", PathBuf::from("report.v2"), start.join("report.v2.tif")),
        ("TIFF", PathBuf::from("photo.NEF"), start.join("photo.tif")),
        ("TIFF", absolute.clone(), absolute),
        ("FITS", PathBuf::from("sky.FTS"), start.join("sky.FTS")),
        ("PSD Document", PathBuf::from("large.PSB"), start.join("large.psd")),
        ("TIFF", PathBuf::new(), start.join("original.tif")),
    ] {
        app.pick_save_as(&original.to_string_lossy(), false, None, |_, _| panic!("handoff must not save")).unwrap();
        let at = last_request(&files).filters.iter().position(|f| f.name == selected).unwrap();
        files.press_action(PickedAction::new(0, typed.to_string_lossy().into_owned(), Some(at))).unwrap();
        app.poll_file_dialog();
        let copy = last_request(&files);
        assert_eq!(copy.title.as_deref(), Some(tl!("Save a Copy").as_ref()));
        assert_eq!(copy.filters[0].name, selected);
        assert_eq!(copy.directory.as_deref(), expected.parent());
        assert_eq!(copy.file_name.as_deref(), expected.file_name().and_then(|n| n.to_str()));
        files.answer(Picked::Cancelled).unwrap();
        app.poll_file_dialog();
        assert_eq!(document(&app), before);
        assert_eq!(app.session.active().unwrap().doc, contents);
    }
}

#[test]
fn the_copy_uses_the_requesting_document_after_a_tab_switch() {
    let (mut app, files) = app();
    let owner = app.active_doc_id().unwrap();
    let copied = std::rc::Rc::new(std::cell::Cell::new(None));
    let captured = copied.clone();
    app.services.export = Some(Box::new(move |doc, _, _| {
        captured.set(Some(doc.id));
        Ok((Vec::new(), Vec::new()))
    }));
    app.services.write = Some(Box::new(|_, _| Ok(())));
    invoke(&mut app, "file.saveAs");
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let other = app.active_doc_id().unwrap();
    assert_ne!(owner, other);
    files.press_action(PickedAction::new(0, "copy.png", None)).unwrap();
    app.poll_file_dialog();
    assert_eq!(app.active_doc_id().unwrap(), other);
    files.answer(Picked::Paths(vec![PathBuf::from("copy.png")])).unwrap();
    app.poll_file_dialog();
    assert_eq!(copied.get(), Some(owner));
    assert_eq!(app.active_doc_id().unwrap(), other);
    assert!(!app.ui.status_error);
}

#[test]
fn closing_the_requesting_document_does_not_open_a_copy_of_another_tab() {
    let (mut app, files) = app();
    invoke(&mut app, "file.saveAs");
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let other = app.active_doc_id().unwrap();
    app.run("file.close", json!({"document": 0})).unwrap();
    let asked = files.requests().len();
    files.press_action(PickedAction::new(0, "copy.png", None)).unwrap();
    app.poll_file_dialog();
    assert_eq!(files.requests().len(), asked);
    assert!(!app.file_dialog_open());
    assert_eq!(app.active_doc_id().unwrap(), other);
    assert!(app.ui.status_error);
    assert_eq!(app.ui.status, "no document");
}

#[test]
fn handing_off_a_close_save_cancels_the_close_before_the_copy_answers() {
    let (mut app, files) = app();
    app.run("layer.new.layer", json!({})).unwrap();
    let before = document(&app);
    let ctx = app.ctx().clone();
    invoke(&mut app, "file.close");
    discard_ui::take(&mut app, &ctx);
    let question = discard_ui::host_id(&app).expect("the document has unsaved changes");
    app.framework.dialogs.set_json_field(&ctx, question, "choice", json!("save")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, question).unwrap();
    assert!(app.discard.is_some() && app.file_dialog_open());

    files.press_action(PickedAction::new(0, "copy", None)).unwrap();
    app.poll_file_dialog();
    assert!(app.discard.is_none(), "the original close received Cancel");
    assert_eq!(last_request(&files).title.as_deref(), Some(tl!("Save a Copy").as_ref()));
    files.answer(Picked::Cancelled).unwrap();
    app.poll_file_dialog();
    discard_ui::take(&mut app, &ctx);
    assert!(!app.file_dialog_open() && discard_ui::host_id(&app).is_none());
    assert_eq!(document(&app), before);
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
