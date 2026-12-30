//! #13846: File › Scripts › Browse… asks for a picker titled "Load" whose one filter is named
//! "Script Files" and keeps today's extensions; other pickers keep their titles and filter names.
//! The requests are read from a scripted file service, so no dialog opens.

use super::*;
use crate::{Services, menus};
use craft::host::{FileFilter, ScriptedFiles};
use std::sync::Arc;

/// An app with an untitled document, over a file service that keeps its dialogs open.
fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>) {
    let files = Arc::new(ScriptedFiles::held());
    let services = Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    (app, files)
}

/// The newest request the file service was given.
fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a request")
}

#[test]
fn browse_asks_for_a_load_picker_with_one_script_filter() {
    let (mut app, files) = app();
    menus::invoke(&mut app, &egui::Context::default(), "file.scripts.browse", json!({})).unwrap();
    let request = last_request(&files);
    assert_eq!(request.kind, PickKind::Open, "one script");
    assert_eq!(request.title.as_deref(), Some("Load"));
    let exts = ["psjs", "ccjs", "jsx", "js", "jsxbin", "json", "txt", "pcdroplet"];
    assert_eq!(request.filters, [FileFilter::new("Script Files", &exts)], "today's extensions");
}

#[test]
fn other_pickers_keep_the_system_title_and_filter_name() {
    let (mut app, files) = app();
    app.open_dialog_file().unwrap();
    let open = last_request(&files);
    assert_eq!(open.title, None, "File › Open");
    assert_eq!(open.filters.first().map(|f| f.name.as_str()), Some("All Formats"));
    files.answer(Picked::Cancelled).expect("a dialog is open");
    app.poll_file_dialog();

    app.pick_file_bytes_filtered(&["cube"], |_, _, _| Ok(Value::Null)).unwrap();
    let lut = last_request(&files);
    assert_eq!(lut.title, None, "a filtered picker (LUTs)");
    assert_eq!(lut.filters, [FileFilter::new("Supported Files", &["cube"])]);
}
