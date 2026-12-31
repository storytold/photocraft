//! #31767: Relink to File… shows a file it can't read in an alert in plain words.

use craft::host::{Picked, ScriptedFiles};
use photocraft_doc::Document;
use serde_json::json;
use std::sync::Arc;

use crate::{PhotocraftApp, Services};

const RELINK: &str = "layer.smartObjects.relinkToFile";

/// A document whose active layer is a smart object. The next file dialog answers with `path`.
fn app(path: &str) -> Box<PhotocraftApp> {
    let services = Services { files: Some(Arc::new(ScriptedFiles::answering(vec![Picked::Paths(vec![path.into()])]))), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app.run("layer.duplicate", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app
}

fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let dialogs = app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert"));
    dialogs.map(|d| d.fields.unwrap()["message"].as_str().unwrap().to_owned()).collect()
}

fn document(app: &PhotocraftApp) -> (Arc<Document>, usize) {
    let state = app.session.active().unwrap();
    (state.doc.clone(), state.history.past_len())
}

/// Files that can't be read: no image at all, or an image cut off in the middle.
fn unreadable() -> Vec<(&'static str, Vec<u8>)> {
    let app = app("");
    let cut = |name: &str| {
        let bytes = photocraft_io::export(&app.session.active().unwrap().doc, name, &Default::default()).unwrap().bytes;
        bytes[..bytes.len() / 3].to_vec()
    };
    let text = b"ordinary text".to_vec();
    vec![
        ("notes.txt", text.clone()),
        ("fake.png", text.clone()),
        ("fake.psd", text.clone()),
        ("art.pdf", text),
        ("cut.png", cut("cut.png")),
        ("cut.psd", cut("cut.psd")),
        // A camera raw by its name and first bytes, cut off after them.
        ("cut.cr2", b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0".to_vec()),
        ("cut.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\"".to_vec()),
    ]
}

/// Relinks to a file `name` with `bytes` through the file dialog, and returns the alerts it shows.
fn relinked(name: &str, bytes: &[u8]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    let mut app = app(path.to_str().unwrap());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, RELINK, json!({})).unwrap();
    app.poll_file_dialog();
    alerts(&app)
}

/// A drawing PhotoCraft only finds too deep is not called damaged.
#[test]
fn a_drawing_nested_too_deeply_keeps_its_reason() {
    let depth = 2000;
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">{}{}</svg>", "<g>".repeat(depth), "</g>".repeat(depth));
    let shown = relinked("deep.svg", svg.as_bytes());
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains("nested") && !shown[0].contains("damaged"), "{}", shown[0]);
}

#[test]
fn an_unreadable_file_shows_one_alert_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in unreadable() {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let mut app = app(path.to_str().unwrap());
        let before = document(&app);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, RELINK, json!({})).unwrap();
        app.poll_file_dialog();

        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "{name}: {shown:?}");
        assert_eq!(shown[0].matches(name).count(), 1, "the file is named once: {}", shown[0]);
        assert!(shown[0].contains("format PhotoCraft cannot open"), "{name}: {}", shown[0]);
        assert!(!["codec", "PSD:", "PDF:", "SVG:", "camera raw"].iter().any(|word| shown[0].contains(word)), "{}", shown[0]);
        assert_eq!(app.ui.status, shown[0]);
        let after = document(&app);
        assert!(Arc::ptr_eq(&before.0, &after.0) && before.1 == after.1, "{name}: the document is unchanged");
    }
}

#[test]
fn a_command_with_a_path_returns_the_error_without_an_alert() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in unreadable() {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let mut app = app("");
        let ctx = app.ctx().clone();
        let error = crate::menus::invoke(&mut app, &ctx, RELINK, json!({"path": path.to_str().unwrap()})).unwrap_err();
        assert_eq!(error.matches(name).count(), 1, "the file is named once: {error}");
        assert_eq!(alerts(&app), Vec::<String>::new());
    }
}

/// An error that is not about the file's contents stays as it was: in the status bar.
#[test]
fn a_missing_file_keeps_its_error() {
    let mut app = app("/no/such/folder/art.png");
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, RELINK, json!({})).unwrap();
    app.poll_file_dialog();
    assert!(app.ui.status_error && !app.ui.status.is_empty());
    assert_eq!(alerts(&app), Vec::<String>::new());
}

/// Artwork PhotoCraft has no importer for is named as that, without the name of a command.
#[test]
fn artwork_without_an_importer_says_what_to_choose() {
    for name in ["art.ai", "art.eps"] {
        let shown = relinked(name, b"ordinary text");
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].contains("AI or EPS") && !shown[0].contains("smartObjects"), "{name}: {}", shown[0]);
    }
}

/// A file that is only too large, or finds too little memory, is not called damaged.
#[test]
fn a_file_too_large_to_read_keeps_its_reason() {
    for (reason, error) in [
        ("inflates past", "can't read smart object contents \"art.svgz\": SVG: compressed SVG inflates past 16777216 bytes"),
        ("Not enough memory", "Not enough memory to render the smart object “art.svgz” (it needs about 9 MB). Close other documents."),
    ] {
        let mut app = app("");
        app.relink_read_failed("/pictures/art.svgz", error.to_owned());
        let shown = alerts(&app);
        assert!(shown.len() == 1 && shown[0].contains(reason) && !shown[0].contains("damaged"), "{shown:?}");
        assert_eq!(shown[0].matches("art.svgz").count(), 1, "the file is named once: {}", shown[0]);
    }
}

/// The SVG renderer's own refusals hold an apostrophe; it does not hide their size words.
#[test]
fn a_drawing_refused_for_its_size_keeps_its_reason() {
    for reason in [
        "SVG: can't rasterise this drawing: the drawing needs about 900 MiB, over the 512 MiB limit",
        "SVG: the drawing's filters are too costly to render: the drawing has too many elements to check for filter cost (visit limit 100000)",
    ] {
        let mut app = app("");
        app.relink_read_failed("/pictures/art.svg", format!("can't read smart object contents \"art.svg\": {reason}"));
        let shown = alerts(&app);
        assert!(shown.len() == 1 && shown[0].contains("limit") && !shown[0].contains("damaged"), "{shown:?}");
    }
}

/// An SVG worker the system could not start says nothing about the file: its reason is kept.
#[test]
fn an_svg_worker_that_could_not_start_keeps_its_reason() {
    let reason = "SVG: could not start the bounded SVG worker: Resource temporarily unavailable (os error 11)";
    let mut app = app("");
    app.relink_read_failed("/pictures/art.svg", format!("can't read smart object contents \"art.svg\": {reason}"));
    let shown = alerts(&app);
    assert!(shown.len() == 1 && shown[0].contains("Resource temporarily unavailable") && !shown[0].contains("damaged"), "{shown:?}");
}

/// A damaged drawing whose file is named like the SVG reader is still called damaged.
#[test]
fn a_damaged_drawing_named_svg_is_called_damaged() {
    let shown = relinked("SVG", b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\"");
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains("format PhotoCraft cannot open"), "{}", shown[0]);
}

/// An entity name that holds a refusal word does not hide a damaged drawing.
#[test]
fn a_damaged_drawing_naming_memory_is_called_damaged() {
    let shown = relinked("memory.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><text>&memory;</text></svg>");
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains("format PhotoCraft cannot open"), "{}", shown[0]);
}
