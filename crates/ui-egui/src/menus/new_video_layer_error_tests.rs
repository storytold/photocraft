//! #31268: New Video Layer from File… shows an OK alert for a file it cannot read.

use std::path::Path;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::{EngineError, Session};
use serde_json::json;

use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;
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

/// Opens a Type Mask edit and deletes its placeholder.
fn open_empty_type_mask(app: &mut PhotocraftApp) {
    app.sync_views();
    app.ui.tool = Tool::HorizontalTypeMask;
    tool_event(app, ToolEvent::Down { x: 2.0, y: 4.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 2.0, y: 4.0 }, egui::Modifiers::NONE);
    testing::frame(app);
    if mask_text(app).is_some_and(|text| !text.is_empty()) {
        testing::key(app, egui::Key::Backspace, egui::Modifiers::NONE);
    }
    assert_eq!(mask_text(app).as_deref(), Some(""));
}

/// The text of the open Type Mask edit.
fn mask_text(app: &PhotocraftApp) -> Option<String> {
    let edit = app.ui.text_edit.as_ref().filter(|edit| edit.mask)?;
    let LayerContent::Text(text) = &app.session.active()?.doc.layer(LayerId(edit.layer))?.content else { return None };
    Some(text.text.clone())
}

/// Picks `path` while an empty Type Mask is open: one alert, and the mask, layers and history stay.
fn refused_with_the_mask_open(path: &Path) {
    let mut app = app_picking(vec![picked(path)]);
    open_empty_type_mask(&mut app);
    let before = state(&app);
    pick(&mut app, COMMAND);
    let name = path.file_name().unwrap().to_string_lossy();
    let shown = alerts(&app);
    assert!(matches!(shown.as_slice(), [message] if message.starts_with(&format!("PhotoCraft cannot read \"{name}\" as footage: "))), "{shown:?}");
    assert_eq!(mask_text(&app).as_deref(), Some(""), "{name}: the mask stays open");
    assert_eq!(state(&app), before, "{name}");
}

#[test]
fn a_missing_file_leaves_an_empty_type_mask_open() {
    let dir = tempfile::tempdir().unwrap();
    refused_with_the_mask_open(&dir.path().join("gone.png"));
}

/// The user went to another tab and began a Pen path there while the picker was open.
#[test]
fn a_missing_file_leaves_a_pen_path_in_another_tab_open() {
    let dir = tempfile::tempdir().unwrap();
    refused_with_pen_open(&dir.path().join("gone.png"));
}

#[test]
fn a_readable_still_leaves_a_mask_and_another_tabs_pen_path_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("still.png");
    std::fs::write(&path, png()).unwrap();
    refused_with_the_mask_open(&path);
    refused_with_pen_open(&path);
}

/// A numbered file whose series has a gap, and the gap's other side.
fn numbered_with_a_gap(dir: &Path) -> std::path::PathBuf {
    for name in ["seq_001.png", "seq_003.png"] {
        std::fs::write(dir.join(name), png()).unwrap();
    }
    dir.join("seq_001.png")
}

#[test]
fn a_numbered_series_with_a_gap_leaves_a_mask_and_another_tabs_pen_path_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = numbered_with_a_gap(dir.path());
    refused_with_the_mask_open(&path);
    refused_with_pen_open(&path);
}

fn refused_with_pen_open(path: &Path) {
    let mut app = app_picking(vec![picked(path)]);
    let ctx = app.ctx().clone();
    super::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.ui.tool = Tool::Pen;
    tool_event(&mut app, ToolEvent::Down { x: 2.0, y: 4.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 2.0, y: 4.0 }, egui::Modifiers::NONE);
    let before = state(&app);
    app.poll_file_dialog();
    app.sync_views();
    assert_eq!(alerts(&app).len(), 1);
    assert_eq!(app.ui.pen.as_ref().map(|pen| pen.draft.knots.len()), Some(1), "the path stays open");
    assert_eq!(state(&app), before);
}

/// The command itself still takes a folder, as an image sequence.
#[test]
fn a_folder_is_refused_though_it_holds_images() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("frames");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("frame.png"), png()).unwrap();
    refused_with_the_mask_open(&folder);
    let mut app = app_picking(vec![]);
    let ctx = app.ctx().clone();
    super::invoke(&mut app, &ctx, COMMAND, json!({"path": folder.to_string_lossy()})).unwrap();
}

/// Opening a pipe that nothing writes to would never return.
#[cfg(unix)]
#[test]
fn a_named_pipe_is_refused_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("pipe.png");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success(), "mkfifo");
    refused_with_the_mask_open(&pipe);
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

/// Picking `seq_003.psd` reads `seq_001.psd` first, so the refusal can name a sibling.
#[test]
fn a_memory_refusal_for_another_file_of_the_series_still_shows_the_alert() {
    let picked = "/clips/seq_003.psd";
    let sibling = "/clips/seq_001.psd";
    for (error, reason) in [
        (
            EngineError::PsdApprovalRequired { name: sibling.into(), required: 9, soft_limit: 8, hard_limit: 16, available_ram: None },
            "opening “seq_001.psd” requires",
        ),
        (EngineError::PsdHardBudget { name: sibling.into(), required: 9, limit: 8, free_memory: None }, "cannot open “seq_001.psd”: its estimated"),
    ] {
        let mut app = app_picking(vec![]);
        let message = app.footage_read_failed(picked, &error);
        assert!(message.starts_with(&format!("PhotoCraft cannot read \"seq_003.psd\" as footage: {reason}")), "{message}");
        assert!(!message.contains("/clips"), "{message}");
        assert_eq!(alerts(&app), [message.as_str()]);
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
fn a_readable_unnumbered_still_explains_the_missing_series_in_the_picker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("still.png");
    std::fs::write(&path, png()).unwrap();
    let mut app = app_picking(vec![picked(&path)]);
    let before = state(&app);
    pick(&mut app, COMMAND);
    assert!(matches!(alerts(&app).as_slice(), [message] if message.contains("still.png") && message.contains("numbered series")));
    assert_eq!(state(&app), before);
}

#[test]
fn a_readable_file_and_replace_footage_work_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (good, bad) = (dir.path().join("good1.png"), dir.path().join("bad.mp4"));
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
