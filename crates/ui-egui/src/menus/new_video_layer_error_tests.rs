//! #31268: New Video Layer from File… shows an OK alert for a file it cannot read.

use std::path::Path;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use egui_kittest::kittest::Queryable;
use photocraft_engine::{EngineError, Session};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "layer.videoLayers.newVideoLayerFromFile";
const REPLACE: &str = "layer.videoLayers.replaceFootage";

fn app_picking(answers: Vec<Picked>) -> Box<PhotocraftApp> {
    let services = Services { files: Some(Arc::new(ScriptedFiles::answering(answers))), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app
}

fn picked(path: &Path) -> Picked {
    Picked::Paths(vec![path.to_path_buf()])
}

fn pick(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    super::invoke(app, &ctx, id, json!({})).unwrap();
    app.poll_file_dialog();
}

fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let open = app.framework.dialogs.open_dialogs().into_iter();
    open.filter(|d| d.key.as_deref() == Some("alert")).map(|d| d.fields.unwrap()["message"].as_str().unwrap().to_owned()).collect()
}

/// Layers, history states and whether there is a timeline.
fn state(app: &PhotocraftApp) -> (usize, usize, bool) {
    let d = app.session.active().unwrap();
    (d.doc.walk().len(), d.history.entries().len(), d.doc.timeline.is_some())
}

fn png() -> Vec<u8> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "frame.png", &Default::default()).unwrap().bytes
}

#[test]
fn a_file_of_an_unknown_type_shows_one_alert_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["bad.mp4", "bad.png", "bad.psd", "bad.gif", "bad.webp", "bad.tif"] {
        let file = dir.path().join(name);
        std::fs::write(&file, "ordinary text").unwrap();
        let mut app = app_picking(vec![picked(&file)]);
        let before = state(&app);
        pick(&mut app, COMMAND);
        let wanted = format!("PhotoCraft cannot read \"{name}\" as footage.");
        assert_eq!(alerts(&app), [wanted.as_str()]);
        assert_eq!(app.ui.status, wanted);
        assert!(app.ui.status_error);
        assert_eq!(state(&app), before);
    }
}

#[test]
fn the_alert_closes_with_its_only_button() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.mp4");
    std::fs::write(&file, "ordinary text").unwrap();
    let mut app = app_picking(vec![picked(&file)]);
    pick(&mut app, COMMAND);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    h.run_steps(3);
    assert!(h.query_by_label("PhotoCraft cannot read \"bad.mp4\" as footage.").is_some());
    assert!(h.query_by_label("Cancel").is_none());
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());
}

#[test]
fn other_read_errors_keep_their_reason_without_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let damaged = dir.path().join("damaged.png");
    let bytes = png();
    std::fs::write(&damaged, &bytes[..40]).unwrap();
    for (file, name) in [(dir.path().join("gone.png"), "gone.png"), (damaged, "damaged.png")] {
        let mut app = app_picking(vec![picked(&file)]);
        let before = state(&app);
        pick(&mut app, COMMAND);
        let shown = alerts(&app);
        let [message] = shown.as_slice() else { panic!("{name}: one alert, not {shown:?}") };
        let reason = message.strip_prefix(&format!("PhotoCraft cannot read \"{name}\" as footage: ")).expect(message);
        assert!(!reason.is_empty() && !reason.contains(name) && !reason.contains('`'), "{reason}");
        assert_eq!(state(&app), before);
    }
}

#[test]
fn a_reason_that_names_the_file_in_its_sentence_loses_the_path_too() {
    let mut app = app_picking(vec![]);
    let path = "/clips/big.psd";
    for (error, reason) in [
        (EngineError::PsdApprovalRequired { name: path.into(), required: 9, soft_limit: 8, hard_limit: 16, available_ram: None }, "opening the file requires"),
        (EngineError::PsdHardBudget { name: path.into(), required: 9, limit: 8, free_memory: None }, "cannot open the file: its estimated"),
        (EngineError::Other(format!("`{path}` page 2: corrupt page")), "page 2: corrupt page"),
        (EngineError::BadParams { cmd: COMMAND.into(), msg: "the canvas is too large to flatten".into() }, "the canvas is too large to flatten"),
    ] {
        let message = app.footage_read_failed(path, &error);
        assert!(message.starts_with(&format!("PhotoCraft cannot read \"big.psd\" as footage: {reason}")), "{message}");
        assert_eq!(message.matches("big.psd").count(), 1, "{message}");
    }
}

#[test]
fn an_error_that_is_not_about_the_file_shows_no_alert() {
    let mut app = app_picking(vec![]);
    let error = EngineError::Disabled(COMMAND.into(), "the document mode has no video layers".into());
    assert_eq!(app.footage_read_failed("/clips/bad.mp4", &error), error.to_string());
    assert!(alerts(&app).is_empty());
}

#[test]
fn cancel_shows_no_alert() {
    let mut app = app_picking(vec![Picked::Cancelled]);
    let before = state(&app);
    pick(&mut app, COMMAND);
    assert!(alerts(&app).is_empty());
    assert!(!app.ui.status_error);
    assert_eq!(state(&app), before);
}

#[test]
fn a_command_with_a_path_gets_the_plain_error_and_no_alert() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.mp4");
    std::fs::write(&file, "ordinary text").unwrap();
    let path = file.to_string_lossy().into_owned();
    let mut app = app_picking(vec![]);
    let ctx = app.ctx().clone();
    let error = super::invoke(&mut app, &ctx, COMMAND, json!({"path": path})).unwrap_err();
    assert_eq!(error, format!("{path}: codec: unrecognized image format"));
    assert!(alerts(&app).is_empty());
}

#[test]
fn a_readable_file_and_replace_footage_work_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (good, bad) = (dir.path().join("good.png"), dir.path().join("bad.mp4"));
    std::fs::write(&good, png()).unwrap();
    std::fs::write(&bad, "ordinary text").unwrap();
    let mut app = app_picking(vec![picked(&good), picked(&bad)]);
    let (layers, _, _) = state(&app);
    pick(&mut app, COMMAND);
    let added = state(&app);
    assert_eq!((added.0, added.2), (layers + 1, true));
    assert!(!app.ui.status_error, "{}", app.ui.status);

    pick(&mut app, REPLACE);
    assert!(alerts(&app).is_empty(), "Replace Footage keeps its status line");
    assert_eq!(app.ui.status, format!("{}: codec: unrecognized image format", bad.display()));
    assert_eq!(state(&app), added);
}
