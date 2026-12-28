//! #31775: Layer › Smart Objects › Replace Contents… asks for a picker titled "Replace File", as in the reference
//! application; File › Open keeps the system's title. The requests are read from a scripted file service, so no dialog
//! opens.

use super::*;
use crate::{Services, menus};
use craft::host::ScriptedFiles;
use std::sync::Arc;

/// An app whose active layer is a smart object, over a file service that keeps its dialogs open.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    (app, files)
}

#[test]
fn replace_contents_asks_for_a_replace_file_picker() {
    let (mut app, files) = app();
    menus::invoke(&mut app, &egui::Context::default(), "layer.smartObjects.replaceContents", json!({})).unwrap();
    let request = files.requests().pop().expect("a request");
    assert_eq!(request.kind, PickKind::Open, "one file");
    assert_eq!(request.title.as_deref(), Some(tl!("Replace File")));
    files.answer(Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();

    app.open_dialog_file().unwrap();
    assert_eq!(files.requests().pop().expect("a request").title, None, "File › Open keeps the system's title");
}
