//! #30677: Layer › Video Layers › Restore All Frames asks before it discards the paint on every frame.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::dialogs::restore_all_frames_prompt::RestoreAllAsk;
use crate::shortcut_dispatch::tests::{app_harness, tap};

const COMMAND: &str = "layer.videoLayers.restoreAllFrames";

/// A blank video layer of three frames, the first two painted, shown at the second one.
pub(crate) fn app() -> Box<PhotocraftApp> {
    app_painted(2)
}

/// [`app`] with the first `frames` frames painted.
fn app_painted(frames: i64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 16, "height": 12})).unwrap();
    app.run("timeline.create", json!({"duration": 3, "fps": 24})).unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    for frame in 0..frames {
        app.run("timeline.setFrame", json!({"frame": frame})).unwrap();
        app.session
            .edit("Paint", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[0.0, 0.0, 1.0, 1.0]);
                Ok(())
            })
            .unwrap();
    }
    app
}

/// Whether paint is left on a frame, the history steps, and the frame shown.
fn state(app: &PhotocraftApp) -> (bool, Vec<String>, usize) {
    let st = app.session.active().unwrap();
    let steps = st.history.entries().iter().map(|entry| entry.to_string()).collect();
    (app.session.is_enabled(COMMAND), steps, st.doc.timeline.as_ref().unwrap().current)
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<RestoreAllAsk>(app).is_some()
}

fn pick(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    super::invoke(app, &ctx, COMMAND, json!({})).unwrap();
}

#[test]
fn escape_keeps_the_paint_and_enter_discards_it_in_one_step() {
    let mut h = app_harness(app());
    let before = state(h.state());
    assert!(before.0);
    for key in [Key::Escape, Key::Enter] {
        pick(h.state_mut());
        h.run_steps(4);
        assert!(asking(h.state()));
        assert_eq!(state(h.state()), before, "it waits for the answer");
        tap(&mut h, key, Modifiers::NONE);
        h.run_steps(4);
        assert!(!asking(h.state()), "{key:?}");
        if key == Key::Escape {
            assert_eq!(state(h.state()), before);
        }
    }
    let (painted, mut steps, frame) = state(h.state());
    assert_eq!((painted, frame, steps.pop().as_deref()), (false, before.2, Some("Restore All Frames")));
    assert_eq!(steps, before.1);
}

#[test]
fn the_question_is_about_the_layer_it_was_opened_for() {
    let mut app = app();
    pick(&mut app);
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    app.session
        .edit("Paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let before = state(&app);
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<RestoreAllAsk>(&app).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert_eq!(state(&app), before, "the other layer keeps its paint");
    assert!(app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn a_document_opened_again_keeps_its_paint() {
    let mut app = app();
    pick(&mut app);
    let document = photocraft_doc::Document::clone(&app.session.active().unwrap().doc);
    app.run("file.close", json!({"save": "discard"})).unwrap();
    let old = document.id;
    app.session.add_document(document, None);
    let before = state(&app);
    assert!(before.0 && app.session.active().unwrap().doc.id == old, "the same ids again");
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<RestoreAllAsk>(&app).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert_eq!(state(&app), before);
}

#[test]
fn one_painted_frame_is_restored_at_once() {
    let mut app = app_painted(1);
    assert!(state(&app).0);
    pick(&mut app);
    assert!(!asking(&app) && !state(&app).0);
}

#[test]
fn a_script_and_an_action_are_not_asked() {
    for playback in [false, true] {
        let mut app = app();
        if playback {
            app.programmatic_playback = true;
            pick(&mut app);
        } else {
            app.run(COMMAND, json!({})).unwrap();
        }
        assert!(!asking(&app) && !state(&app).0, "playback {playback}");
    }
}

#[test]
fn an_answer_from_automation_is_judged_as_the_command() {
    let mut app = app();
    pick(&mut app);
    let before = state(&app);
    app.services.automation_command =
        Some(Box::new(|id, _| if id == COMMAND { Err(photocraft_engine::EngineError::Other("restore denied".into())) } else { Ok(()) }));
    app.automation_input = true;
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<RestoreAllAsk>(&app).unwrap();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).unwrap_err().contains("restore denied"));
    assert!(app.framework.dialogs.confirm_by_id(&ctx, id), "as Enter does");
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert!(app.ui.status.contains("restore denied"), "{}", app.ui.status);
    assert_eq!(state(&app), before);
}
