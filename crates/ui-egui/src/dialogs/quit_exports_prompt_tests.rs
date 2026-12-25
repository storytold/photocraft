//! Quitting while an export writes its files asks first, and never waits for the export.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::jobs::Started;
use serde_json::json;

use super::*;

const QUIT: &str = "Quit Anyway";

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app over one saved document.
fn app() -> App {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(8).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.background_jobs = true;
        app
    });
    h.run_steps(4);
    h
}

/// An export as `command` runs it: one file, then the second once `gate` opens. It doesn't look at
/// a cancel, as one stuck in a slow read or write doesn't. A Data Sets export holds the document.
fn export(h: &mut App, command: &str, dir: &std::path::Path, gate: &Arc<AtomicBool>) {
    let (dir, gate) = (dir.to_owned(), gate.clone());
    let started = h.state_mut().session.start_job(
        command,
        json!({}),
        "Batch",
        command == "file.export.dataSetsAsFiles",
        move |_| {
            std::fs::write(dir.join("1.png"), b"one").unwrap();
            while !gate.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::fs::write(dir.join("2.png"), b"two").unwrap();
            Ok(json!({"files": []}))
        },
        |_, result| Ok(result),
    );
    assert!(matches!(started, Ok(Started::Job(_))));
}

fn step_until(h: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let t = Instant::now();
    while !done(h) {
        assert!(t.elapsed() < Duration::from_secs(60), "{what}");
        h.step();
    }
}

/// One frame with the window's close button pressed; whether the close was held.
fn close_held(h: &mut App) -> bool {
    let mut info = egui::ViewportInfo::default();
    info.events.push(egui::ViewportEvent::Close);
    let mut input = egui::RawInput::default();
    input.viewports.insert(egui::ViewportId::ROOT, info);
    let mut out = crate::app::framework::close_path_frame(h.state_mut(), input);
    out.textures_delta.clear();
    // Focus raises the window for a question; macOS cancels every close, to quit its own way.
    out.viewport_output.remove(&egui::ViewportId::ROOT).is_some_and(|o| o.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Focus)))
}

fn asked(h: &App) -> bool {
    open(h.state())
}

/// Frames until the export has run long enough for a progress window to cover the app.
fn run_a_while(h: &mut App) {
    step_until(h, "the export runs", |h| h.state().session.jobs().iter().all(|j| j.elapsed_ms > 1500.0));
    h.run_steps(3);
}

#[test]
fn cancel_keeps_the_app_open_and_the_export_writes_every_file() {
    for command in EXPORTS {
        let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
        let mut h = app();
        export(&mut h, command, dir.path(), &gate);
        assert!(close_held(&mut h), "{command}: the close waits for an answer");
        assert!(asked(&h), "{command}");
        h.run_steps(3);
        h.get_by_label("Cancel").click();
        step_until(&mut h, "Cancel closes the question", |h| !asked(h));
        gate.store(true, Ordering::Relaxed);
        step_until(&mut h, "the export ends", |h| !h.state().session.has_jobs());
        assert!(dir.path().join("1.png").exists() && dir.path().join("2.png").exists(), "{command}: nothing is missing");
        assert!(!close_held(&mut h), "{command}: with the export done the app just quits");
    }
}

/// The worker never answers: the quit goes on without it.
#[test]
fn quit_anyway_does_not_wait_for_a_stuck_export() {
    for command in EXPORTS {
        let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
        let mut h = app();
        export(&mut h, command, dir.path(), &gate);
        assert!(close_held(&mut h), "{command}");
        run_a_while(&mut h);
        h.get_by_label(QUIT).click();
        step_until(&mut h, "the answer is taken", |h| !asked(h));
        assert!(!close_held(&mut h), "{command}: the window closes");
        assert!(h.state().session.has_jobs(), "{command}: while the export is still stuck");
        assert!(close_held(&mut h), "{command}: the answer was for that quit only");
        gate.store(true, Ordering::Relaxed);
    }
}

/// A stuck export can't keep an unsaved document from being given up either.
#[test]
fn quit_anyway_still_asks_about_unsaved_changes() {
    for command in EXPORTS {
        let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
        let mut h = app();
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        export(&mut h, command, dir.path(), &gate);
        let ctx = h.ctx.clone();
        // File › Exit asks through the same question as the close button.
        crate::menus::invoke(h.state_mut(), &ctx, "file.exit", json!({})).unwrap();
        assert!(asked(&h) && h.state().discard.is_none(), "{command}: one question at a time");
        h.run_steps(3);
        h.get_by_label(QUIT).click();
        step_until(&mut h, "the answer is taken", |h| !asked(h));
        assert!(close_held(&mut h), "{command}");
        assert!(h.state().discard.is_some(), "{command}: the unsaved document is asked about");
        run_a_while(&mut h);
        h.get_by_label("Don't Save").click();
        step_until(&mut h, "the unsaved question is answered", |h| h.state().discard.is_none());
        assert!(!close_held(&mut h), "{command}: the window closes");
        gate.store(true, Ordering::Relaxed);
    }
}

/// Quitting again at the unsaved-changes question keeps that question; once it is cancelled, the
/// next quit asks about the export again.
#[test]
fn quitting_again_keeps_the_unsaved_question_until_it_is_cancelled() {
    for command in EXPORTS {
        let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
        let mut h = app();
        h.state_mut().run("layer.new.layer", json!({})).unwrap();
        export(&mut h, command, dir.path(), &gate);
        assert!(close_held(&mut h), "{command}");
        h.run_steps(3);
        h.get_by_label(QUIT).click();
        step_until(&mut h, "the answer is taken", |h| !asked(h));
        assert!(close_held(&mut h), "{command}");
        h.run_steps(3);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.exit", json!({})).unwrap();
        assert!(!asked(&h), "{command}: File › Exit asks nothing more");
        assert!(close_held(&mut h) && !asked(&h), "{command}: nor does the close button");
        assert!(h.state().discard.is_some(), "{command}: the unsaved question stays");
        h.run_steps(3);
        h.get_by_label("Cancel").click();
        step_until(&mut h, "the unsaved question is cancelled", |h| h.state().discard.is_none());
        assert!(close_held(&mut h) && asked(&h), "{command}: a new quit asks about the export again");
        assert!(h.state().discard.is_none(), "{command}: one question at a time");
        gate.store(true, Ordering::Relaxed);
    }
}

#[test]
fn escape_answers_the_question_and_leaves_the_export_running() {
    for command in EXPORTS {
        let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
        let mut h = app();
        export(&mut h, command, dir.path(), &gate);
        assert!(close_held(&mut h), "{command}");
        run_a_while(&mut h);
        h.key_press(egui::Key::Escape);
        step_until(&mut h, "Escape closes the question", |h| !asked(h));
        assert!(!h.state().ui.status.contains("Canceled"), "{command}: {}", h.state().ui.status);
        gate.store(true, Ordering::Relaxed);
        step_until(&mut h, "the export ends", |h| !h.state().session.has_jobs());
        assert!(dir.path().join("2.png").exists(), "{command}");
        assert!(!h.state().ui.status.contains("Canceled"), "{command}: {}", h.state().ui.status);
    }
}

/// Nothing can be drawn once the window's GPU device is lost, so nothing may be asked.
#[test]
fn a_lost_window_quits_without_the_question() {
    let (dir, gate) = (tempfile::tempdir().unwrap(), Arc::new(AtomicBool::new(false)));
    let mut h = app();
    export(&mut h, "file.automate.batch", dir.path(), &gate);
    h.state_mut().window_lost = true;
    assert!(!close_held(&mut h));
    assert!(!asked(&h));
    gate.store(true, Ordering::Relaxed);
}
