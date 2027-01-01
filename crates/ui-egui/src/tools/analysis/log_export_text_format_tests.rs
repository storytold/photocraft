//! #30804: Export in the Measurement Log writes tab-delimited UTF-16 text, with a histogram file per row in a folder beside it.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;

use crate::tools::analysis::export_log;
use crate::{PhotocraftApp, Services};

/// An app with three measurements of a 100 x 50 px red selection, of an RGB, a Grayscale and a Lab document,
/// whose Export is answered with `path`.
fn app(path: PathBuf) -> Box<PhotocraftApp> {
    app_with(Arc::new(craft::host::ScriptedFiles::answering([craft::host::Picked::Paths(vec![path])])))
}

/// [`app`] with the file dialogs of `files`.
fn app_with(files: Arc<craft::host::ScriptedFiles>) -> Box<PhotocraftApp> {
    let services =
        Services { files: Some(files), write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    for mode in ["rgb", "grayscale", "lab"] {
        app.run("file.new", json!({"width": 120, "height": 60, "mode": mode, "name": format!("a \"{mode}\"")})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 50})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    }
    app
}

/// Lets the picker answer; the status line's error, if any.
fn export(app: &mut PhotocraftApp) -> Option<String> {
    export_log(app, None).unwrap();
    app.poll_file_dialog();
    app.ui.status_error.then(|| app.ui.status.clone())
}

#[test]
fn the_text_and_the_histogram_files_have_the_measured_form() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Stones.txt");
    let mut app = app(path.clone());
    assert_eq!(export(&mut app), None);

    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0xff, 0xfe]), "a little endian byte order mark");
    let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    let lines: Vec<Vec<&str>> = text.strip_suffix("\r\n").unwrap().split("\r\n").map(|line| line.split('\t').collect()).collect();
    assert_eq!(lines.len(), 4, "{text}");
    let cell = |row: usize, name: &str| lines[row][lines[0].iter().position(|cell| *cell == format!("\"{name}\"")).unwrap()];
    let decimal = if crate::i18n::decimal_separator() == Some(',') { ',' } else { '.' };
    let number = |text: &str| text.replace('.', &decimal.to_string());
    assert_eq!(cell(1, "Area"), number("\"5000.000000\""));
    assert_eq!((cell(1, "Count"), cell(1, "Document"), cell(1, "Length")), ("\"1\"", "\"a \"\"rgb\"\"\"", ""));
    assert_eq!(cell(1, "Scale"), number("\"1 pixel(s) = 1.0000 pixels\""));
    let time = chrono::DateTime::parse_from_str(cell(1, "Date and Time").trim_matches('"'), "%Y-%m-%dT%H:%M:%S%:z").unwrap();
    assert_eq!(time.offset(), time.with_timezone(&chrono::Local).offset(), "local time");

    // Histograms of other modes were not measured: they stay in their cells.
    assert_eq!(cell(1, "Histogram"), "\"Histogram-1.csv\"");
    for row in [2, 3] {
        assert!(cell(row, "Histogram").contains(" 5000 "), "{}", cell(row, "Histogram"));
    }
    let data = folder.path().join("Stones Data");
    assert_eq!(std::fs::read_dir(&data).unwrap().count(), 1);
    let histogram = std::fs::read_to_string(data.join("Histogram-1.csv")).unwrap();
    let channels: Vec<Vec<u32>> = histogram.strip_suffix('\n').unwrap().split('\n').map(|line| line.split(',').map(|n| n.parse().unwrap()).collect()).collect();
    for (channel, level) in channels.iter().zip([255, 0, 0]) {
        assert_eq!((channel.len(), channel[level], channel.iter().sum()), (256, 5000, 5000));
    }
    assert_eq!(channels.len(), 3);
    assert!(app.save_dirs.values().any(|remembered| remembered == folder.path()), "the next export starts there");
}

#[test]
fn a_histogram_file_that_cannot_be_written_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Stones.txt");
    std::fs::write(folder.path().join("Stones Data"), "in the way").unwrap();
    let mut app = app(path.clone());
    let error = export(&mut app).unwrap();
    assert!(error.contains("histogram files"), "{error}");
    assert!(path.exists());
}

/// The folder of the active document wins over the one the last export went to.
#[test]
fn an_export_starts_in_the_folder_of_the_active_document() {
    let [first, second] = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let files = Arc::new(craft::host::ScriptedFiles::held());
    let mut app = app_with(files.clone());
    export_log(&mut app, None).unwrap();
    files.answer(craft::host::Picked::Paths(vec![first.path().join("Stones.txt")])).expect("a dialog is open");
    app.poll_file_dialog();
    assert!(!app.ui.status_error, "{}", app.ui.status);

    app.session.set_active(0);
    let document = app.session.active().unwrap().doc.id;
    app.save_dirs.insert(document, second.path().to_path_buf());
    export_log(&mut app, None).unwrap();
    assert_eq!(files.requests().pop().expect("a request").directory.as_deref(), Some(second.path()));
}
