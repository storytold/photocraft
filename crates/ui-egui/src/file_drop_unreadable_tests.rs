//! A dropped file that isn't an image gets the same alert on the canvas as on the tab bar (#30965).

use craft::ui::runtime::drag::OsFile;
use serde_json::json;

use crate::PhotocraftApp;
use crate::file_open::DropTo;

#[test]
fn a_text_file_dropped_on_the_canvas_alerts_without_its_path_and_the_rest_is_placed() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    let text = dir.join("notes.txt");
    std::fs::write(&text, b"bad").unwrap();
    let other = dir.join("more.txt");
    std::fs::write(&other, b"bad").unwrap();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    let image = dir.join("photo.png");
    let bytes = photocraft_io::export(&app.session.active().unwrap().doc, "p.png", &Default::default()).unwrap().bytes;
    std::fs::write(&image, bytes).unwrap();
    let ctx = app.ctx().clone();
    let layers = app.session.active().unwrap().doc.layers.len();

    let files = [text, other, image]
        .into_iter()
        .map(|path| {
            let mut file = OsFile::default();
            file.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            file.path = Some(path);
            file
        })
        .collect();
    app.open_dropped(&ctx, files, DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);

    let alerts: Vec<String> = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.and_then(|f| f.get("message").and_then(serde_json::Value::as_str).map(str::to_owned)))
        .collect();
    let expected = ["notes.txt", "more.txt"].map(|name| format!("Could not open \"{name}\" because PhotoCraft does not recognize this type of file."));
    assert_eq!(alerts, expected, "each file keeps its own alert");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1, "the image dropped with it is placed");
}
