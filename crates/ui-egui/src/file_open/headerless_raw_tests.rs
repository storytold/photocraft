//! #29381: File › Open of a `.raw` file without a header asks how to read it in Raw Options instead
//! of reporting that it isn't a camera raw. Camera raws, files of another known format, several files
//! picked together and other extensions open as before. Without the GUI: `automation/tests/it/headerless_raw.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::OpenDialog;
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::json;

use crate::dialogs::raw_options_ui::KIND;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured file: 16 bytes holding 0, 16, 32, … 240.
fn ramp() -> Vec<u8> {
    (0..16u8).map(|i| i * 16).collect()
}

/// A fresh folder for `case` holding `files` (name, bytes); returns the files' paths.
fn folder(case: &str, files: &[(&str, &[u8])]) -> (PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("photocraft-headerless-raw-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paths = files
        .iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    (dir, paths)
}

/// An app with no document whose File › Open dialog answers `paths`, under a harness that runs
/// the dialog host and the file dialog. `PHOTOCRAFT_RAW_OPEN_SNAPSHOTS` renders it with wgpu.
fn harness(paths: &[String]) -> H {
    let services = Services {
        files: Some(Arc::new(ScriptedFiles::answering([Picked::Paths(paths.iter().map(PathBuf::from).collect())]))),
        import: Some(Box::new(|name, bytes, opts| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| format!("{name}: {e}"))
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    // A camera raw opens straight into a document, not into Camera Raw.
    app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": false}})).unwrap();
    let builder = Harness::<'static, Box<PhotocraftApp>>::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0));
    let builder = if std::env::var_os("PHOTOCRAFT_RAW_OPEN_SNAPSHOTS").is_some() { builder.wgpu() } else { builder };
    builder.build_ui_state(
        |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    )
}

/// File › Open, answered by the harness's file dialog.
fn file_open(h: &mut H) {
    let ctx = h.ctx.clone();
    assert_eq!(crate::menus::invoke(h.state_mut(), &ctx, "file.open", json!({})), Ok(json!({"fileDialog": "open"})));
    h.run_steps(3);
}

/// `PHOTOCRAFT_RAW_OPEN_SNAPSHOTS=<dir>` saves what the window shows as `<dir>/<name>.png`.
fn capture(h: &mut H, name: &str) {
    if let Some(dir) = std::env::var_os("PHOTOCRAFT_RAW_OPEN_SNAPSHOTS") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    }
}

fn dialogs(h: &H) -> Vec<OpenDialog> {
    h.state().framework.dialogs.open_dialogs()
}

fn raw_options(h: &H) -> Option<OpenDialog> {
    dialogs(h).into_iter().find(|d| d.key.as_deref() == Some(KIND))
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    dialogs(h).into_iter().filter(|d| d.key.as_deref() == Some("alert")).map(|d| d.fields.unwrap()["message"].as_str().unwrap_or_default().to_owned()).collect()
}

fn doc_count(h: &H) -> usize {
    h.state().session.documents().len()
}

/// The active document's pixels as 8-bit gray values, row by row.
fn gray_bytes(app: &PhotocraftApp) -> Vec<u8> {
    let doc = &app.session.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    let (w, h) = (doc.size.width as i32, doc.size.height as i32);
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| (surface.pixel(x, y)[0] * 255.0).round() as u8).collect()
}

fn dng() -> Vec<u8> {
    let (w, h) = (24, 16);
    DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535)).build()
}

fn png() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "valid.png", &Default::default()).unwrap().bytes
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn file_open_of_a_headerless_raw_shows_raw_options_with_4_by_4_and_no_alert() {
    let _gpu = photocraft_testkit::gpu_lock();
    let (dir, paths) = folder("asks", &[("ramp16.raw", &ramp())]);
    let mut h = harness(&paths);
    file_open(&mut h);
    capture(&mut h, "29381-file-open");
    assert!(alerts(&h).is_empty(), "no error alert: {:?}", alerts(&h));
    let dialog = raw_options(&h).expect("File › Open asks in Raw Options");
    let f = dialog.fields.unwrap();
    assert_eq!(
        [&f["width"], &f["height"], &f["channels"], &f["depth"], &f["header"]],
        [&json!(4), &json!(4), &json!(1), &json!("8"), &json!(0)],
        "4 × 4, Count 1, 8 Bits, Header Size 0"
    );
    assert!(h.query_by_label_contains("Describe \"ramp16.raw\": (16 bytes)").is_some(), "the title line names the file and its size");
    assert_eq!(doc_count(&h), 0, "nothing opens before OK");
    assert!(!h.state().ui.status_error, "no error on the status line: {}", h.state().ui.status);
    cleanup(&dir);
}

#[test]
fn ok_opens_the_4_by_4_grayscale_document_with_the_file_bytes_in_row_order() {
    let (dir, paths) = folder("ok", &[("ramp16.raw", &ramp())]);
    let mut h = harness(&paths);
    file_open(&mut h);
    let id = raw_options(&h).expect("Raw Options is open").id;
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(raw_options(&h).is_none() && alerts(&h).is_empty());
    let app = h.state();
    assert_eq!(app.session.documents().len(), 1);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!((doc.name.as_str(), doc.size.width, doc.size.height), ("ramp16.raw", 4, 4));
    assert_eq!((doc.mode, doc.depth), (photocraft_color::ColorMode::Grayscale, photocraft_color::SampleType::U8));
    assert_eq!(doc.layers.len(), 1, "one layer");
    assert!(doc.is_background(doc.layers[0].id), "the layer is the Background");
    assert_eq!(gray_bytes(app), ramp());
    cleanup(&dir);
}

#[test]
fn cancel_and_escape_open_nothing_and_show_no_error() {
    let (dir, paths) = folder("cancel", &[("ramp16.raw", &ramp())]);
    let mut h = harness(&paths);
    file_open(&mut h);
    let id = raw_options(&h).expect("Raw Options is open").id;
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialogs(&h).is_empty(), "no dialog and no alert: {:?}", dialogs(&h));
    assert_eq!(doc_count(&h), 0);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    let mut h = harness(&paths);
    file_open(&mut h);
    assert!(raw_options(&h).is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(dialogs(&h).is_empty(), "no dialog and no alert: {:?}", dialogs(&h));
    assert_eq!(doc_count(&h), 0);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    cleanup(&dir);
}

#[test]
fn a_camera_raw_named_raw_opens_as_before_and_a_damaged_one_keeps_its_error() {
    let camera = dng();
    let (dir, paths) = folder("camera", &[("camera.raw", &camera)]);
    let mut h = harness(&paths);
    file_open(&mut h);
    assert!(raw_options(&h).is_none() && alerts(&h).is_empty(), "{:?}", dialogs(&h));
    assert_eq!(doc_count(&h), 1, "the camera raw opens");
    cleanup(&dir);

    // Cut short past its header: still a camera raw by its first bytes, which the reader refuses.
    let damaged = &camera[..camera.len() / 2];
    assert!(photocraft_io::raw::is_raw(damaged));
    let (dir, paths) = folder("damaged", &[("damaged.raw", damaged)]);
    let mut h = harness(&paths);
    file_open(&mut h);
    assert!(raw_options(&h).is_none(), "no Raw Options for a camera raw");
    assert_eq!(doc_count(&h), 0);
    let messages = alerts(&h);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("damaged.raw") && !messages[0].contains("file.openAs"), "its own error: {}", messages[0]);
    cleanup(&dir);
}

#[test]
fn a_raw_named_file_of_another_known_format_opens_as_before() {
    let (dir, paths) = folder("png", &[("picture.raw", &png())]);
    let mut h = harness(&paths);
    file_open(&mut h);
    assert!(dialogs(&h).is_empty(), "{:?}", dialogs(&h));
    assert_eq!(doc_count(&h), 1);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.name.as_str(), doc.size.width, doc.size.height), ("picture.raw", 2, 2));
    cleanup(&dir);
}

/// Cases the issue lists as not measured keep their alert: a headerless file picked with another, the
/// same bytes under another extension or none, and files of 0 and 1 byte.
#[test]
fn unmeasured_cases_keep_their_alert() {
    let ramp = ramp();
    let (dir, paths) =
        folder("unmeasured", &[("ramp16.raw", &ramp), ("other.raw", &ramp), ("ramp16.dat", &ramp), ("ramp16", &ramp), ("empty.raw", &[]), ("one.raw", &[7])]);
    let mut h = harness(&paths[..2]);
    file_open(&mut h);
    assert!(raw_options(&h).is_none(), "two files picked together: no Raw Options");
    assert_eq!(alerts(&h).len(), 1, "one alert for the set: {:?}", alerts(&h));
    for path in &paths[2..] {
        let mut h = harness(std::slice::from_ref(path));
        file_open(&mut h);
        assert!(raw_options(&h).is_none(), "{path}: no Raw Options");
        assert_eq!(alerts(&h).len(), 1, "{path}: {:?}", alerts(&h));
        assert_eq!(doc_count(&h), 0, "{path}");
    }
    cleanup(&dir);
}
