//! #26911: Layer › Smart Objects › Export Contents writes the embedded file as it is, so its save dialog offers that
//! file's own type alone ("Smart Object File"), as measured in the reference application. The other save dialogs keep
//! their lists, and the command run with a path still converts by the path's extension (#4846). The requests are read
//! from a scripted file service, so no dialog opens.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{PickKind, PickRequest, Picked, ScriptedFiles};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services, menus};

const EXPORT_CONTENTS: &str = "layer.smartObjects.exportContents";

/// What the app's writer was given: each path with its bytes.
type Written = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// An app whose active layer is a smart object embedding a file named `contents.<ext>`, with that file's bytes. `.svg`
/// contents are a drawing; every other extension is the document exported in that format.
fn app_embedding(ext: &str) -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written, Vec<u8>) {
    let files = Arc::new(ScriptedFiles::held());
    let (app, written, bytes) = app_embedding_with(ext, Services { files: Some(files.clone()), ..Default::default() });
    assert_eq!(files.open(), 0, "placing by path opens no dialog");
    (app, files, written, bytes)
}

/// [`app_embedding`] with the file service of `services`.
fn app_embedding_with(ext: &str, services: Services) -> (Box<PhotocraftApp>, Written, Vec<u8>) {
    let written: Written = Default::default();
    let w = written.clone();
    let services = Services {
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            w.borrow_mut().push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        ..services
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    let name = format!("contents.{ext}");
    let bytes = if ext == "svg" {
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="#00f"/></svg>"##.to_vec()
    } else {
        photocraft_io::export(&app.session.active().unwrap().doc, &name, &Default::default()).unwrap().bytes
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join(&name);
    std::fs::write(&source, &bytes).unwrap();
    app.run("file.placeEmbedded", json!({"path": source.to_str().unwrap(), "smartObject": true})).unwrap();
    (app, written, bytes)
}

/// The Export Contents dialog the menu item opens.
fn asked(app: &mut PhotocraftApp, files: &ScriptedFiles) -> PickRequest {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, EXPORT_CONTENTS, json!({})).unwrap();
    let request = files.requests().pop().expect("a dialog is open");
    assert_eq!(request.kind, PickKind::Save, "{request:?}");
    request
}

/// The file types of `request`: each name with its extensions.
fn types(request: &PickRequest) -> Vec<(String, Vec<String>)> {
    request.filters.iter().map(|f| (f.name.clone(), f.extensions.clone())).collect()
}

#[test]
fn the_dialog_lists_only_the_embedded_files_own_type() {
    // `.pgm` is a type the other save dialogs rename to `.pnm`; the contents are not encoded again, so it stays.
    for ext in ["png", "tif", "psd", "psb", "pdf", "pgm"] {
        let (mut app, files, _, _) = app_embedding(ext);
        let request = asked(&mut app, &files);
        assert_eq!(types(&request), [(tl!("Smart Object File").to_string(), vec![ext.to_string()])], "the types for .{ext}");
        assert_eq!(request.file_name.as_deref(), Some(format!("contents.{ext}").as_str()), "the suggested name for .{ext}");
    }
}

#[test]
fn a_name_typed_without_an_extension_gets_the_embedded_files_extension() {
    let (mut app, files, _, _) = app_embedding("png");
    // The file service adds the request's suggested extension to an answer typed without one.
    assert_eq!(asked(&mut app, &files).suggested_extension.as_deref(), Some("png"));
}

#[test]
fn a_name_typed_with_another_extension_is_kept_and_nothing_is_converted() {
    let (mut app, files, written, embedded) = app_embedding("png");
    asked(&mut app, &files);
    files.answer(Picked::Paths(vec![PathBuf::from("/out/ext-test.jpg")])).expect("a dialog is open");
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert_eq!(*written.borrow(), [("/out/ext-test.jpg".to_string(), embedded)]);
}

#[test]
fn the_other_save_dialogs_keep_their_lists() {
    let (mut app, files, _, _) = app_embedding("png");
    let ctx = app.ctx().clone();
    for command in ["file.saveAs", "file.saveACopy"] {
        menus::invoke(&mut app, &ctx, command, json!({})).unwrap();
        let request = files.requests().pop().expect("a dialog is open");
        assert!(request.filters.len() > 1, "{command}: {:?}", types(&request));
        assert!(request.filters.iter().all(|f| f.name != tl!("Smart Object File")), "{command}: {:?}", types(&request));
        files.answer(Picked::Cancelled).expect("a dialog is open");
        app.poll_file_dialog();
    }
    app.pick_export("contents.png", |_, _| Ok(Value::Null)).unwrap();
    let request = files.requests().pop().expect("a dialog is open");
    assert!(request.filters.len() > 1, "export: {:?}", types(&request));
    assert_eq!(request.filters[0].extensions.first().map(String::as_str), Some("png"), "export starts on the suggested type");
}

#[test]
fn contents_not_measured_keep_the_full_list() {
    let (mut app, files, _, _) = app_embedding("svg");
    let request = asked(&mut app, &files);
    assert!(request.filters.len() > 1, "{:?}", types(&request));
    assert_eq!(request.filters[0].extensions, ["svg"], "the list still starts on the contents' type");
}

/// Renames the embedded file of the active smart object, as a PSD can carry a file PhotoCraft does not decode.
fn rename_contents(app: &mut PhotocraftApp, file_name: &str) {
    use photocraft_doc::{LayerContent, SmartSource};
    let st = app.session.active_mut().unwrap();
    let layer = st.active_layer.unwrap();
    let LayerContent::Smart(smart) = &mut Arc::make_mut(st.doc_mut()).layer_mut(layer).unwrap().content else { panic!("smart") };
    let SmartSource::Embedded { file_name: name, .. } = &mut smart.source else { panic!("embedded") };
    *name = file_name.into();
}

#[test]
fn embedded_video_and_camera_raw_files_keep_the_full_list() {
    for ext in ["mov", "mxf", "mts", "m2ts", "3gp", "srf"] {
        let (mut app, files, _, _) = app_embedding("png");
        rename_contents(&mut app, &format!("clip.{ext}"));
        let request = asked(&mut app, &files);
        assert!(request.filters.len() > 1, "the types for .{ext}: {:?}", types(&request));
    }
}

#[test]
fn the_command_with_a_path_still_converts_by_the_paths_extension() {
    let (mut app, files, written, embedded) = app_embedding("png");
    let ctx = app.ctx().clone();
    let dir = tempfile::tempdir().unwrap();
    let jpeg = dir.path().join("out.jpg");
    let result = menus::invoke(&mut app, &ctx, EXPORT_CONTENTS, json!({"path": jpeg.to_str().unwrap()})).unwrap();
    assert_eq!(files.open(), 0, "no dialog when the call gives its path");
    assert!(written.borrow().is_empty(), "the engine writes the file itself");
    assert_eq!(result["converted"], json!(true), "{result}");
    let saved = std::fs::read(&jpeg).unwrap();
    assert!(saved.starts_with(&[0xff, 0xd8]), "a JPEG stream");
    assert_ne!(saved, embedded);
    // The contents' own extension writes the file as it is.
    let png = dir.path().join("out.png");
    menus::invoke(&mut app, &ctx, EXPORT_CONTENTS, json!({"path": png.to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read(&png).unwrap(), embedded);
}

/// Export Contents of a PNG answered with `typed` in the folder `dir`, through the desktop file service, which settles
/// the answer's extension before the command sees it. Returns the name written.
#[cfg(not(target_arch = "wasm32"))]
fn written_name(dir: &std::path::Path, typed: &str) -> String {
    use craft::host::Files;
    let (files, panels) = craft::dialogs::service::FileService::new(craft::host::Wake::none());
    let files = Arc::new(files);
    let services = Services { files: Some(files.clone()), file_panels: Some(panels), ..Default::default() };
    let (mut app, written, embedded) = app_embedding_with("png", services);
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, EXPORT_CONTENTS, json!({})).unwrap();
    files.answer_next(Picked::Paths(vec![dir.join(typed)])).unwrap();
    app.pump_files_in(None);
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let written = written.borrow();
    let [(path, bytes)] = written.as_slice() else { panic!("one file is written for {typed}: {:?}", written.iter().map(|w| &w.0).collect::<Vec<_>>()) };
    assert_eq!(*bytes, embedded, "the contents are written as they are for {typed}");
    PathBuf::from(path).file_name().unwrap().to_string_lossy().into_owned()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_file_service_keeps_a_typed_extension_and_completes_a_bare_name() {
    let dir = tempfile::tempdir().unwrap();
    // The one listed type is not appended to a name that has another extension.
    assert_eq!(written_name(dir.path(), "ext-test.jpg"), "ext-test.jpg");
    assert_eq!(written_name(dir.path(), "ext-test.png"), "ext-test.png");
    assert_eq!(written_name(dir.path(), "ext-test"), "ext-test.png");
}

/// The request the desktop file service holds for the dialog on screen.
#[cfg(not(target_arch = "wasm32"))]
fn pending(files: &craft::dialogs::service::FileService) -> PickRequest {
    use craft::host::Files;
    files.pending_pick().expect("a dialog is open").request
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_untitled_document_prefers_the_contents_folder_to_the_document_folder() {
    let saved = tempfile::tempdir().unwrap();
    let contents = tempfile::tempdir().unwrap();
    for remembered in [false, true] {
        let (files, panels) = craft::dialogs::service::FileService::new(craft::host::Wake::none());
        let mut folders = vec![("document".to_string(), saved.path().to_path_buf())];
        if remembered {
            folders.push(("contents".to_string(), contents.path().to_path_buf()));
        }
        let files = Arc::new(files.with_last_folders(folders.into_iter().collect()));
        let services = Services { files: Some(files.clone()), file_panels: Some(panels), ..Default::default() };
        // An untitled document that was never saved has no folder of its own to start in.
        let (mut app, _, _) = app_embedding_with("png", services);
        let ctx = app.ctx().clone();
        menus::invoke(&mut app, &ctx, EXPORT_CONTENTS, json!({})).unwrap();
        let request = pending(&files);
        assert_eq!(request.filters.len(), 1, "the one-type dialog: {:?}", types(&request));
        let expected = if remembered { contents.path() } else { saved.path() };
        assert_eq!(request.directory.as_deref(), Some(expected));
    }
}
