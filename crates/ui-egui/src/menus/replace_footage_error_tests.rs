//! #31793: Replace Footage… shows an OK alert for a file it cannot read, as New Video Layer from File… does.

use std::path::{Path, PathBuf};

use craft::host::Picked;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::new_video_layer_error_tests::{alerts, app_picking, mask_text, open_empty_type_mask, pick, picked, png, state};
use crate::PhotocraftApp;

const COMMAND: &str = "layer.videoLayers.replaceFootage";

/// An app with a video layer made from `folder`/first1.png; the next file dialog gives `answer`.
fn app_with_footage(folder: &Path, answer: Picked) -> Box<PhotocraftApp> {
    let first = write(folder, "first1.png", &png());
    let mut app = app_picking(vec![picked(&first), answer]);
    pick(&mut app, "layer.videoLayers.newVideoLayerFromFile");
    assert!(!app.ui.status_error, "{}", app.ui.status);
    app
}

fn write(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let file = folder.join(name);
    std::fs::write(&file, bytes).unwrap();
    file
}

/// Layers, history states, timeline, and the footage file and length of the active video layer.
fn footage(app: &PhotocraftApp) -> (usize, usize, bool, String, usize) {
    let (layers, states, timeline) = state(app);
    let d = app.session.active().unwrap();
    let video = d.active_layer.and_then(|id| d.doc.layer(id)).and_then(|l| l.video.as_ref()).unwrap();
    (layers, states, timeline, format!("{:?}", video.source), video.frames.len())
}

#[test]
fn a_file_of_an_unknown_type_shows_one_alert_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["bad.mp4", "bad.png", "bad.psd", "bad.gif", "bad.webp", "bad.tif"] {
        let mut app = app_with_footage(dir.path(), picked(&write(dir.path(), name, b"ordinary text")));
        let before = footage(&app);
        pick(&mut app, COMMAND);
        let wanted = format!("PhotoCraft cannot read \"{name}\" as footage.");
        assert_eq!(alerts(&app), [wanted.as_str()]);
        assert_eq!(app.ui.status, wanted);
        assert!(app.ui.status_error);
        assert_eq!(footage(&app), before);
    }
}

#[test]
fn the_alert_closes_with_its_only_button() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_footage(dir.path(), picked(&write(dir.path(), "bad.mp4", b"ordinary text")));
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

/// A missing file, a damaged image and a folder: today's reason, without the path.
#[test]
fn other_read_errors_keep_their_reason_without_the_path() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "damaged.png", &png()[..40]);
    std::fs::create_dir(dir.path().join("frames")).unwrap();
    write(&dir.path().join("frames"), "frame.png", &png());
    for name in ["gone.png", "damaged.png", "frames"] {
        let mut app = app_with_footage(dir.path(), picked(&dir.path().join(name)));
        let before = footage(&app);
        pick(&mut app, COMMAND);
        let shown = alerts(&app);
        let [message] = shown.as_slice() else { panic!("{name}: one alert, not {shown:?}") };
        let reason = message.strip_prefix(&format!("PhotoCraft cannot read \"{name}\" as footage: ")).expect(message);
        assert!(!reason.is_empty() && !reason.contains(name) && !reason.contains('`'), "{reason}");
        assert_eq!(footage(&app), before);
    }
}

#[test]
fn a_missing_file_leaves_an_empty_type_mask_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_footage(dir.path(), picked(&dir.path().join("gone.png")));
    open_empty_type_mask(&mut app);
    pick(&mut app, COMMAND);
    assert_eq!(alerts(&app).len(), 1);
    assert_eq!(mask_text(&app).as_deref(), Some(""), "the mask stays open");
}

/// The user selected another layer while the picker was open: nothing is wrong with the file.
#[test]
fn a_layer_without_footage_shows_no_alert() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["good.png", "bad.mp4"] {
        let contents = if name == "good.png" { png() } else { b"ordinary text".to_vec() };
        let mut app = app_with_footage(dir.path(), picked(&write(dir.path(), name, &contents)));
        let ctx = app.ctx().clone();
        super::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let before = state(&app);
        app.poll_file_dialog();
        assert!(alerts(&app).is_empty(), "{name}: {:?}", alerts(&app));
        assert!(app.ui.status_error, "{name}");
        assert_eq!(state(&app), before, "{name}");
    }
}

#[test]
fn cancel_shows_no_alert() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_footage(dir.path(), Picked::Cancelled);
    let before = footage(&app);
    pick(&mut app, COMMAND);
    assert!(alerts(&app).is_empty());
    assert!(!app.ui.status_error);
    assert_eq!(footage(&app), before);
}

#[test]
fn a_command_with_a_path_gets_the_plain_error_and_no_alert() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "bad.mp4", b"ordinary text").to_string_lossy().into_owned();
    let mut app = app_with_footage(dir.path(), Picked::Cancelled);
    let ctx = app.ctx().clone();
    let error = super::invoke(&mut app, &ctx, COMMAND, json!({"path": path})).unwrap_err();
    assert_eq!(error, format!("{path}: codec: unrecognized image format"));
    assert!(alerts(&app).is_empty());
}

#[test]
fn a_readable_file_replaces_the_footage_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_footage(dir.path(), picked(&write(dir.path(), "second.png", &png())));
    let before = footage(&app);
    pick(&mut app, COMMAND);
    let after = footage(&app);
    assert!(alerts(&app).is_empty() && !app.ui.status_error, "{}", app.ui.status);
    assert_eq!((after.0, after.1), (before.0, before.1 + 1));
    assert!(before.3.contains("first1.png") && after.3.contains("second.png"), "{} {}", before.3, after.3);
}

/// A new video layer refuses a still image outside a numbered series, also while a type mask is open. Replace Footage takes it.
#[test]
fn a_still_image_without_a_number_replaces_the_footage_while_a_type_mask_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_footage(dir.path(), picked(&write(dir.path(), "second.png", &png())));
    open_empty_type_mask(&mut app);
    pick(&mut app, COMMAND);
    assert!(alerts(&app).is_empty() && !app.ui.status_error, "{}", app.ui.status);
    assert!(footage(&app).3.contains("second.png"), "{}", footage(&app).3);
}
