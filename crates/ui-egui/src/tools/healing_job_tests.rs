//! Healing strokes run as background jobs on the desktop: the stroke stays drawn until it lands, and
//! the next press waits for it instead of being refused.

use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::state::Tool;

/// The whole app with jobs on worker threads, and `tool` on a document that fills the canvas.
fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
        s.execute("tools.setBrush", json!({"brush": {"size": 80, "pressureSize": false}})).unwrap();
        s.execute("paint.stroke", json!({"points": [[0, 200], [600, 200]], "size": 9})).unwrap();
        s.execute("cloneSource.set", json!({"source": [100, 80]})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        app.background_jobs = true;
        app
    });
    h.state_mut().ui.tool = tool;
    h.state_mut().ui.tool_options.healing_aligned = true;
    h.run_steps(2);
    h
}

fn steps(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// One real pointer event of the primary button, `pressed` or let go, and the frame that takes it.
fn button(h: &mut Harness<'static, Box<PhotocraftApp>>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.step();
}

#[test]
fn a_press_while_healing_is_computed_waits_for_it_and_is_not_lost() {
    for tool in [Tool::SpotHealing, Tool::Healing] {
        let mut h = harness(tool);
        let before = steps(&h);
        let (from, to) = (to_screen(h.state(), [150.0, 200.0]), to_screen(h.state(), [450.0, 210.0]));
        h.event(Event::PointerMoved(from));
        h.step();
        button(&mut h, from, true);
        h.event(Event::PointerMoved(to));
        h.step();
        button(&mut h, to, false);
        let app = h.state();
        assert!(crate::jobs_ui::healing_job(app).is_some(), "{tool:?}: the stroke is computed in the background: {}", app.ui.status);
        assert!(app.trail.is_some() || app.live_stroke.is_some(), "{tool:?}: the stroke stays drawn meanwhile");
        assert!(crate::jobs_ui::status_job(app).is_none(), "{tool:?}: no Cancel button, whose own press would wait for the stroke");

        button(&mut h, to, true);
        assert_eq!(steps(&h), before + 1, "{tool:?}: the press waited for the first stroke");
        assert_eq!(h.state().ui.clone_offset.is_some(), tool == Tool::Healing, "{tool:?}: an aligned source goes on from it");
        button(&mut h, to, false);
        // Automation and menus send commands without a press: they wait too.
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(steps(&h), before + 1, "{tool:?}: the undo took back the second stroke, not the first");
        h.run_steps(2);
        assert!(h.state().trail.is_none() && h.state().live_stroke.is_none(), "{tool:?}: nothing is left drawn over the result");
    }
}
