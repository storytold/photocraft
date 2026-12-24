//! #17591: a brush stroke pressed while a background job (a filter, say) runs on the document is
//! refused at the press with the job's reason in the status bar. Before, it was drawn live and then
//! dropped at the release, whose message the job's own "done" status soon replaced. A job that
//! starts during the stroke still refuses the commit at the release, which names the job. Driven
//! through real pointer input on the canvas.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// A 100 × 100 document with an empty layer above a white Background, `tool` active.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 10, "pressureSize": false}})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    app
}

/// A background job on the active document that runs until `gate` opens; returns its id.
fn hold(app: &mut PhotocraftApp, gate: &Arc<AtomicBool>) -> photocraft_engine::jobs::JobId {
    let open = gate.clone();
    let started = app
        .session
        .start_job(
            "test.hold",
            json!({}),
            "Radial Blur",
            true,
            move |ctx| {
                while !open.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    let photocraft_engine::jobs::Started::Job(job) = started else { panic!("the job ran inline") };
    job
}

fn end(app: &mut PhotocraftApp, gate: &Arc<AtomicBool>, job: photocraft_engine::jobs::JobId) {
    gate.store(true, Ordering::Relaxed);
    app.session.cancel_job(job);
    app.session.join_cancelled_jobs();
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn stroke(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 20.0, y: 50.0, pressure: 1.0 }, NONE);
    for x in (30..=80).step_by(10) {
        tool_event(app, ToolEvent::Move { x: f64::from(x), y: 50.0, pressure: 1.0 }, NONE);
    }
    tool_event(app, ToolEvent::Up { x: 80.0, y: 50.0 }, NONE);
}

/// The active layer's alpha at (x, y).
fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

/// A press while the job runs starts no stroke and says why; once the job is gone the same stroke paints.
#[test]
fn a_stroke_pressed_while_a_job_runs_is_refused_with_its_reason() {
    for tool in [Tool::Brush, Tool::Pencil, Tool::Eraser, Tool::Smudge] {
        let mut app = app(tool);
        let before = steps(&app);
        let gate = Arc::new(AtomicBool::new(false));
        let job = hold(&mut app, &gate);
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 50.0, pressure: 1.0 }, NONE);
        assert!(crate::canvas::paint_tool::stroking(&app).is_none(), "{tool:?}: no stroke starts");
        assert!(app.live_stroke.is_none(), "{tool:?}: nothing is drawn");
        assert!(app.ui.status_error, "{tool:?}: the refusal is an error");
        assert!(app.ui.status.contains("Radial Blur"), "{tool:?}: the status names the job: {}", app.ui.status);
        tool_event(&mut app, ToolEvent::Move { x: 60.0, y: 50.0, pressure: 1.0 }, NONE);
        tool_event(&mut app, ToolEvent::Up { x: 60.0, y: 50.0 }, NONE);
        assert_eq!(steps(&app), before, "{tool:?}: no history step");
        end(&mut app, &gate, job);
        if tool == Tool::Brush {
            stroke(&mut app);
            assert_eq!(steps(&app), before + 1, "the stroke paints once the job is gone");
            assert!(alpha(&app, 50, 50) > 0.0);
        }
    }
}

/// A job that starts while the button is down: the release can't commit, and says why (as before
/// this change; kept as a guard).
#[test]
fn a_stroke_released_while_a_job_runs_says_why_it_was_not_kept() {
    let mut app = app(Tool::Brush);
    let before = steps(&app);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 50.0, pressure: 1.0 }, NONE);
    tool_event(&mut app, ToolEvent::Move { x: 60.0, y: 50.0, pressure: 1.0 }, NONE);
    assert!(crate::canvas::paint_tool::stroking(&app).is_some(), "the stroke is under way");
    let gate = Arc::new(AtomicBool::new(false));
    let job = hold(&mut app, &gate);
    tool_event(&mut app, ToolEvent::Up { x: 80.0, y: 50.0 }, NONE);
    assert_eq!(steps(&app), before, "the engine refuses the commit");
    assert!(app.ui.status_error, "the release reports it");
    assert!(app.ui.status.contains("Radial Blur"), "the status names the job: {}", app.ui.status);
    end(&mut app, &gate, job);
}

/// A Remove stroke that only adds to the pending brushed area runs no command, so a running job
/// doesn't refuse it; the pending area grows and nothing is journaled.
#[test]
fn a_pending_remove_stroke_still_works_while_a_job_runs() {
    let mut app = app(Tool::Remove);
    app.ui.tool_options.remove_after_each_stroke = false;
    let before = steps(&app);
    let gate = Arc::new(AtomicBool::new(false));
    let job = hold(&mut app, &gate);
    stroke(&mut app);
    assert!(!app.remove_pending.is_empty(), "the stroke joined the pending area");
    assert!(!app.ui.status_error, "no refusal: {}", app.ui.status);
    assert_eq!(steps(&app), before, "no history step");
    end(&mut app, &gate, job);
}
