//! #12902: File › Export › Quick Export as PNG on a document with artboards asks for a folder and
//! writes one PNG per artboard there, named after the board and at its size. A document without
//! artboards keeps the save dialog.

use super::*;
use craft::host::{PickKind, Picked, ScriptedFiles};

fn app(files: &Arc<ScriptedFiles>) -> Box<PhotocraftApp> {
    let services = crate::Services {
        files: Some(files.clone()),
        export: Some(Box::new(|doc, path, settings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app
}

fn size(path: &std::path::Path) -> (u32, u32) {
    let doc = photocraft_io::import(&path.to_string_lossy(), &std::fs::read(path).unwrap()).unwrap().document;
    (doc.size.width, doc.size.height)
}

#[test]
fn quick_export_of_artboards_asks_for_a_folder_and_writes_a_png_per_board() {
    let out = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 30], "name": "Artboard 1"})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [200, 0, 60, 50], "name": "Artboard 2"})).unwrap();
    quick_export_png(&mut app).unwrap();
    assert_eq!(files.requests().last().unwrap().kind, PickKind::Folder);
    files.answer(Picked::Paths(vec![out.path().to_path_buf()])).unwrap();
    app.poll_file_dialog();
    let mut written: Vec<String> = std::fs::read_dir(out.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    written.sort();
    assert_eq!(written, ["Artboard 1.png", "Artboard 2.png"], "status: {}", app.ui.status);
    assert_eq!(size(&out.path().join("Artboard 1.png")), (40, 30));
    assert_eq!(size(&out.path().join("Artboard 2.png")), (60, 50));
    assert_eq!(app.ui.status, "Exported 2 files");
}

#[test]
fn quick_export_without_artboards_keeps_the_save_dialog() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    quick_export_png(&mut app).unwrap();
    assert_ne!(files.requests().last().unwrap().kind, PickKind::Folder);
}

/// One artboard writes one file, and the status says so in the singular.
#[test]
fn quick_export_of_one_artboard_reports_one_file() {
    let out = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    app.run("layer.new.artboard", json!({"rect": [0, 0, 40, 30], "name": "Artboard 1"})).unwrap();
    quick_export_png(&mut app).unwrap();
    files.answer(Picked::Paths(vec![out.path().to_path_buf()])).unwrap();
    app.poll_file_dialog();
    assert!(out.path().join("Artboard 1.png").is_file(), "status: {}", app.ui.status);
    assert_eq!(app.ui.status, "Exported 1 file");
}
