//! #20314: after a save writes a document's file, Save As of an untitled flat document starts on that
//! format, unless Edit › Customize Save Dialog File Formats disables it or it can't keep the document (a
//! transparent one and JPEG); File › Save follows the same rule. A layered document keeps PSD.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use serde_json::json;

use super::filters::SAVE_FILTERS;
use crate::{PhotocraftApp, Services, menus};

/// An app whose file dialogs stay open until the test answers them and whose writer records the
/// paths it wrote, with an untitled flat document named "First".
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Rc<RefCell<Vec<String>>>) {
    let files = Arc::new(ScriptedFiles::held());
    let written: Rc<RefCell<Vec<String>>> = Default::default();
    let w = written.clone();
    let services = Services {
        export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new())))),
        write: Some(Box::new(move |path: &str, _: &[u8]| {
            w.borrow_mut().push(path.to_string());
            Ok(())
        })),
        files: Some(files.clone()),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4, "name": "First"})).unwrap();
    (app, files, written)
}

/// The name File › Save As suggests for the active document; the dialog is cancelled.
fn suggested(app: &mut PhotocraftApp, files: &ScriptedFiles) -> String {
    suggested_by(app, files, "file.saveAs")
}

/// The name `command` (File › Save or File › Save As) suggests for the active document; the dialog is cancelled.
fn suggested_by(app: &mut PhotocraftApp, files: &ScriptedFiles, command: &str) -> String {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, command, json!({})).unwrap();
    let name = files.requests().pop().expect("a dialog is open").file_name.unwrap_or_default();
    files.answer(Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();
    name
}

#[test]
fn an_untitled_flat_document_starts_on_the_format_last_saved_to() {
    let (mut app, files, written) = app();
    assert_eq!(suggested(&mut app, &files), "First.psd", "nothing saved yet: PSD");

    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from("/out/First.png")])).expect("a dialog is open");
    app.poll_file_dialog();
    assert_eq!(written.borrow().as_slice(), ["/out/First.png"], "{}", app.ui.status);

    app.run("file.new", json!({"width": 4, "height": 4, "name": "Second"})).unwrap();
    assert_eq!(suggested(&mut app, &files), "Second.png", "a new untitled flat document starts on PNG");

    // Disabled in Customize Save Dialog File Formats, the remembered type gives way to PSD.
    let enabled = ["psd", "tif", "psb"];
    let disabled: Vec<&str> = SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).filter(|id| !enabled.contains(id)).collect();
    app.run("edit.customizeSaveFormats", json!({"enabled": enabled, "disabled": disabled})).unwrap();
    assert_eq!(suggested(&mut app, &files), "Second.psd", "PNG disabled: PSD");
}

#[test]
fn a_layered_untitled_document_keeps_psd() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from("/out/First.png")])).expect("a dialog is open");
    app.poll_file_dialog();

    app.run("file.new", json!({"width": 4, "height": 4, "name": "Layered"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(suggested(&mut app, &files), "Layered.psd", "a flat format would drop the layers");
}

#[test]
fn a_transparent_untitled_document_is_not_offered_the_jpeg_last_saved_to() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({"path": "/out/First.jpg", "quality": 8})).unwrap();
    assert_eq!(written.borrow().as_slice(), ["/out/First.jpg"], "{}", app.ui.status);

    app.run("file.new", json!({"width": 4, "height": 4, "name": "Opaque"})).unwrap();
    assert_eq!(suggested(&mut app, &files), "Opaque.jpg", "an opaque untitled document starts on JPEG");

    // A JPEG can't keep the transparency, so Save As doesn't list it: the usual suggestion stays.
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Clear", "background": "transparent"})).unwrap();
    assert_eq!(suggested(&mut app, &files), "Clear.psd", "JPEG drops the transparency");
    assert_eq!(suggested_by(&mut app, &files, "file.save"), "Clear.psd", "File › Save, with no format list, too");
}

#[test]
fn file_save_of_an_untitled_document_skips_a_disabled_remembered_type() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from("/out/First.png")])).expect("a dialog is open");
    app.poll_file_dialog();

    app.run("file.new", json!({"width": 4, "height": 4, "name": "Second"})).unwrap();
    assert_eq!(suggested_by(&mut app, &files, "file.save"), "Second.png", "File › Save starts on PNG too");

    // File › Save lists every type, so the disabled type is left out before the dialog opens.
    let enabled = ["psd", "tif", "psb"];
    let disabled: Vec<&str> = SAVE_FILTERS.iter().map(|(_, exts)| exts[0]).filter(|id| !enabled.contains(id)).collect();
    app.run("edit.customizeSaveFormats", json!({"enabled": enabled, "disabled": disabled})).unwrap();
    assert_eq!(suggested_by(&mut app, &files, "file.save"), "Second.psd", "PNG disabled: PSD");
}
