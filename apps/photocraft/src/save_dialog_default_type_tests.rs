//! #26069: every Save As starts on the type the app suggests, whatever type a cancelled dialog
//! ended on. The picker request lists that type first, with the suggested name's extension as its
//! first extension, and the desktop file service starts the OS dialog on the first type (on
//! Windows through the dialog's type index, so it cannot bring back the type it remembered). The
//! requests are read from a scripted file service, so no dialog opens.

use std::path::Path;
use std::sync::Arc;

use craft::host::{PickKind, PickRequest, Picked, ScriptedFiles};
use photocraft_ui_egui::{PhotocraftApp, Services, menus};
use serde_json::json;

/// An app with an untitled document, over a file service that keeps its dialogs open.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files)
}

/// Runs File › Save As from the menu, reads its request and cancels the dialog.
fn save_as(app: &mut PhotocraftApp, files: &ScriptedFiles) -> PickRequest {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, "file.saveAs", json!({})).unwrap();
    let request = files.requests().pop().expect("Save As asked for a file");
    assert_eq!(request.kind, PickKind::Save, "{request:?}");
    files.answer(Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
    request
}

/// The extension of the request's suggested name, lowercase.
fn name_extension(request: &PickRequest) -> String {
    let name = request.file_name.as_deref().expect("Save As suggests a name");
    Path::new(name).extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// The type the dialog starts on is the first one: it lists the suggested name's extension first,
/// so a name typed bare gets the extension of the suggested type.
fn assert_starts_on(request: &PickRequest, ext: &str) {
    assert_eq!(name_extension(request), ext, "the suggested name: {request:?}");
    assert_eq!(request.suggested_extension.as_deref(), Some(ext), "{request:?}");
    let first = request.filters.first().expect("Save As lists its types");
    assert_eq!(first.extensions.first().map(String::as_str), Some(ext), "the first type is the suggested one: {request:?}");
    let later = request.filters.iter().skip(1).filter(|filter| filter.extensions.first().map(String::as_str) == Some(ext)).count();
    assert_eq!(later, 0, "no later type also starts with .{ext}, which a dialog could start on instead: {request:?}");
}

#[test]
fn an_untitled_document_starts_on_psd_after_a_cancelled_save_as() {
    let (mut app, files) = app();
    let first = save_as(&mut app, &files);
    assert_starts_on(&first, "psd");
    let again = save_as(&mut app, &files);
    assert_eq!(again, first, "a cancelled dialog leaves no trace in the next request");
    assert_starts_on(&again, "psd");
}

#[test]
fn a_document_starts_on_its_own_format_after_a_cancelled_save_as() {
    let (mut app, files) = app();
    app.session.active_mut().unwrap().source_filename = Some("poster.psb".into());
    let first = save_as(&mut app, &files);
    assert_starts_on(&first, "psb");
    let again = save_as(&mut app, &files);
    assert_eq!(again, first, "a cancelled dialog leaves no trace in the next request");
    assert_starts_on(&again, "psb");
}
