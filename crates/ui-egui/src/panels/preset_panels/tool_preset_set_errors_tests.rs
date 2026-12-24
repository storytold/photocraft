//! #28406: a tool preset set whose file is damaged or gone is refused in plain words that name it, without the id of
//! the command that refused it, and the list stays as it was.

use craft::host::{Picked, ScriptedFiles};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::json;
use std::sync::Arc;

use super::*;
use crate::Services;

/// 17 bytes that are no preset file.
const DAMAGED: &[u8] = b"not a preset file";

fn app(files: &Arc<ScriptedFiles>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    app.session.presets_mut().tool_presets = vec![ToolPreset { name: "Mine".into(), tool: "brush".into(), options: json!({}) }];
    app
}

fn answer<T: std::any::Any>(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<T>(app).expect("the question is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The open alert's text; it and the status bar name no command.
fn message(app: &PhotocraftApp) -> String {
    assert_eq!(alerts::alerts(app).len(), 1, "one alert is open");
    let message = app.framework.dialogs.open_dialogs().iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).unwrap();
    for text in [&message, &app.ui.status] {
        assert!(!text.is_empty() && !text.contains("tool.presets") && !text.contains("parameters"), "{text}");
    }
    message
}

/// Picks the saved set at `path`, with Append or with Replace and no saving, checks that the list stays as it was
/// and gives the alert's text.
fn refused(path: &std::path::Path, append: bool) -> String {
    let mut app = app(&Arc::new(ScriptedFiles::held()));
    let before = app.session.presets().tool_presets.clone();
    ask_replace(&mut app, Source::Saved(path.to_string_lossy().into_owned()));
    if append {
        answer::<ReplaceQuestion>(&mut app, "alternate");
    } else {
        answer::<ReplaceQuestion>(&mut app, "proceed");
        answer::<SaveQuestion>(&mut app, "alternate");
    }
    assert_eq!(app.session.presets().tool_presets, before, "the list is unchanged");
    message(&app)
}

#[test]
fn a_saved_set_with_a_damaged_file_is_named_and_called_no_tool_preset_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Broken set.pcpresets");
    std::fs::write(&path, DAMAGED).unwrap();
    for append in [true, false] {
        let message = refused(&path, append);
        assert!(message.contains("Broken set") && message.contains("not a tool preset file"), "{message}");
    }
}

#[test]
fn a_saved_set_whose_file_is_gone_is_named_and_called_not_found() {
    let dir = tempfile::tempdir().unwrap();
    for append in [true, false] {
        let message = refused(&dir.path().join("Gone set.pcpresets"), append);
        assert!(message.contains("Gone set") && message.contains("not found"), "{message}");
        assert!(!message.contains(&*dir.path().to_string_lossy()), "the name, not the path: {message}");
    }
}

/// A preset file without tool presets is a readable file: the alert gives that reason instead of calling it damaged.
#[test]
fn a_set_without_tool_presets_keeps_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Empty set.pcpresets");
    let mut session = photocraft_engine::Session::new();
    session.presets_mut().tool_presets.clear();
    session.execute("tool.presets.save", json!({"path": path.to_string_lossy()})).unwrap();
    let message = refused(&path, true);
    assert!(message.contains("Empty set") && message.contains("no tool presets"), "{message}");
}

#[test]
fn load_and_replace_name_a_damaged_file_without_the_command() {
    for mode in ["append", "replace"] {
        let files = Arc::new(ScriptedFiles::held());
        let mut app = app(&files);
        let before = app.session.presets().tool_presets.clone();
        load(&mut app, mode);
        files.answer(Picked::Contents(vec![("/sets/Broken.pcpresets".into(), DAMAGED.to_vec())])).expect("the Load dialog is open");
        app.poll_file_dialog();
        let message = message(&app);
        assert!(message.contains("Broken.pcpresets") && message.contains("not a tool preset file"), "{message}");
        assert_eq!(app.session.presets().tool_presets, before, "the list is unchanged");
    }
}

/// A job on the active document refuses every set: the alert names the job to wait for.
#[test]
fn a_running_job_refuses_a_set_without_the_command() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for source in [Source::Defaults, Source::Bundled("type"), Source::Saved("/sets/Mine.pcpresets".into())] {
        let mut app = app(&Arc::new(ScriptedFiles::held()));
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        let before = app.session.presets().tool_presets.clone();
        let gate = Arc::new(AtomicBool::new(false));
        let open = gate.clone();
        let work = move |ctx: &photocraft_engine::jobs::JobCtx| {
            // Bounded, so a target that runs the work inline (wasm) ends the job instead of hanging the test.
            for _ in 0..10_000 {
                if open.load(Ordering::Relaxed) {
                    break;
                }
                ctx.check()?;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(())
        };
        let started = app.session.start_job("test.hold", json!({}), "Radial Blur", true, work, |_, ()| Ok(json!({}))).unwrap();
        let photocraft_engine::jobs::Started::Job(job) = started else { panic!("the job ran inline") };
        ask_replace(&mut app, source);
        answer::<ReplaceQuestion>(&mut app, "alternate");
        let message = message(&app);
        assert!(message.contains("Radial Blur") && message.contains("still running"), "{message}");
        assert_eq!(app.session.presets().tool_presets, before, "the list is unchanged");
        gate.store(true, Ordering::Relaxed);
        app.session.cancel_job(job);
        app.session.join_cancelled_jobs();
    }
}
