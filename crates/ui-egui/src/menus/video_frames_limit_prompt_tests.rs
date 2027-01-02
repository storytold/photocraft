//! #26747: File › Import › Video Frames to Layers warns before it imports footage with more than 500 frames.
//! Continue (the default) imports the first 500 into a new document (#26742), Cancel changes nothing, and shorter
//! footage imports with no question.

use std::path::Path;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_codecs::web::{GifFrame, encode_gif_animated};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "file.import.videoFramesToLayers";
const TITLE: &str = "Import Video To Layers";
type H = Harness<'static, Box<PhotocraftApp>>;

/// Writes a 2x2 GIF of `frames` frames into `dir`, the folder the picker is answered with.
fn footage(dir: &Path, frames: usize) {
    let list: Vec<GifFrame> =
        (0..frames).map(|i| GifFrame { indices: vec![0; 4], palette: vec![[(i % 256) as u8, 0, 0]], transparent: None, delay_cs: 3 }).collect();
    std::fs::write(dir.join("clip.gif"), encode_gif_animated(2, 2, &list, true).unwrap()).unwrap();
}

/// A small document, with the menu item chosen and its folder picker answered with a folder of `frames` frames.
fn imported(frames: usize) -> (H, tempfile::TempDir) {
    imported_after(frames, |_| {})
}

/// [`imported`] with `prepare` run on the new document before the menu item is chosen.
fn imported_after(frames: usize, prepare: impl FnOnce(&mut PhotocraftApp)) -> (H, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    footage(dir.path(), frames);
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2, "height": 2})).unwrap();
    prepare(&mut app);
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::dialogs::run(app, ui);
            app.poll_file_dialog();
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    files.answer(Picked::Paths(vec![dir.path().to_path_buf()])).expect("the folder picker is open");
    h.run_steps(4);
    (h, dir)
}

/// The number of open documents, and the active one's layer count and history length.
fn state(h: &H) -> (usize, usize, usize) {
    let st = h.state().session.active().unwrap();
    (h.state().session.documents().len(), st.doc.layer_count(), st.history.past_len())
}

fn asking(h: &H) -> bool {
    h.query_by_role_and_label(Role::Dialog, TITLE).is_some()
}

#[test]
fn footage_over_the_limit_warns_and_cancel_changes_nothing() {
    let (mut h, _dir) = imported(501);
    let (documents, layers, steps) = state(&h);
    assert_eq!((documents, layers), (1, 1), "nothing is imported before the answer");
    let warning = h.get_by_role_and_label(Role::Dialog, TITLE);
    warning.get_by_label_contains("Frames will be limited to 500.");
    warning.get_by_role_and_label(Role::Button, "Continue");
    warning.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(!asking(&h), "Cancel closes the warning");
    assert_eq!(state(&h), (documents, layers, steps), "and opens no document and leaves the open one and its history alone");
}

/// The document, its history length and where a floating selection is.
fn floating_state(app: &PhotocraftApp) -> (Arc<photocraft_doc::Document>, usize, Option<(i32, i32)>) {
    let st = app.session.active().unwrap();
    (Arc::clone(&st.doc), st.history.past_len(), photocraft_engine::float_cmds::floating(st).map(|f| f.offset))
}

#[test]
fn asking_and_cancel_leave_a_moved_floating_selection_floating() {
    let mut before = None;
    let (mut h, _dir) = imported_after(501, |app| {
        app.run("select.all", json!({})).unwrap();
        app.run("select.float", json!({"dx": 1})).unwrap();
        before = Some(floating_state(app));
    });
    let (doc, steps, offset) = before.unwrap();
    assert_eq!(offset, Some((1, 0)));
    let unchanged = |h: &H| {
        let (now, history, floating) = floating_state(h.state());
        Arc::ptr_eq(&now, &doc) && (history, floating) == (steps, offset)
    };
    assert!(asking(&h) && unchanged(&h), "the question changes nothing");
    h.get_by_role_and_label(Role::Dialog, TITLE).get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(!asking(&h) && unchanged(&h), "nor does Cancel");
}

#[test]
fn continue_is_the_default_and_imports_the_first_500_frames_as_one_step() {
    let (mut h, _dir) = imported(501);
    let (documents, _, _) = state(&h);
    assert!(asking(&h), "the warning opens");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!asking(&h), "Enter answers Continue");
    let (now, layers, steps) = state(&h);
    assert_eq!((now, layers), (documents + 1, 500), "a new document holds the first 500 frames");
    assert_eq!(steps, 0, "with the History of an opened document, its Open state and no step past it");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

#[test]
fn footage_within_the_limit_imports_without_a_warning() {
    let (h, _dir) = imported(3);
    assert!(!asking(&h), "no warning for 3 frames");
    assert_eq!((state(&h).0, state(&h).1), (2, 3), "the 3 frames are the layers of a new document");
}
