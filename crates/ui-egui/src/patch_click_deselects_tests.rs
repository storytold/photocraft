//! #21822: a click with the Patch or Content-Aware Move tool outside the selection deselects, as the Lasso's click
//! does. A ⇧ click adds nothing and a click inside the selection moves nothing, so both keep the selection.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// A 200 x 120 document with a 40 x 30 rectangle selected at 40,40 and `tool` active.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 120, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 40, "height": 30, "mode": "replace"})).unwrap();
    app.ui.tool = tool;
    // The selection's contextual task bar (#16752) hangs under the selection and would take the presses below.
    app.ui.panels.context_task_bar = false;
    app
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64, m: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
}

fn selected(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.selection.as_ref().is_some_and(|s| !s.content_bounds().is_empty())
}

/// The number of History states.
fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The Patch tool (#21822) and the Content-Aware Move tool (#33335).
const TOOLS: [Tool; 2] = [Tool::Patch, Tool::ContentAwareMove];

#[test]
fn a_click_outside_the_selection_deselects() {
    for tool in TOOLS {
        let mut app = app(tool);
        let before = steps(&app);
        click(&mut app, 150.0, 100.0, Modifiers::NONE);
        assert!(!selected(&app), "{tool:?}: the click outside dropped the selection");
        assert!(!app.ui.status_error, "{tool:?}: {}", app.ui.status);
        assert_eq!(app.session.journal.iter().last().map(|(id, _)| id.as_str()), Some("select.deselect"), "{tool:?}");
        assert_eq!(steps(&app), before + 1, "{tool:?}: one Deselect step");
        assert!(crate::dialogs::alerts::alerts(&app).is_empty(), "{tool:?}: no alert");
    }
}

#[test]
fn a_shift_click_or_a_click_inside_keeps_the_selection() {
    for tool in TOOLS {
        let mut app = app(tool);
        let before = steps(&app);
        click(&mut app, 150.0, 100.0, Modifiers::SHIFT);
        assert!(selected(&app), "{tool:?}: a ⇧ click adds nothing");
        click(&mut app, 55.0, 50.0, Modifiers::NONE);
        assert!(selected(&app), "{tool:?}: a click inside moves nothing");
        assert_eq!(steps(&app), before, "{tool:?}: no History state");
    }
}

/// The options bar's Add, Subtract and Intersect keep today's behaviour: a click outside leaves the Content-Aware Move
/// tool's selection and History alone (#33335).
#[test]
fn a_click_outside_keeps_the_selection_in_add_subtract_and_intersect_modes() {
    for mode in 1..=3 {
        let mut app = app(Tool::ContentAwareMove);
        app.ui.set_selection_mode(mode);
        let before = steps(&app);
        click(&mut app, 150.0, 100.0, Modifiers::NONE);
        assert!(selected(&app), "mode {mode}: the click outside keeps the selection");
        assert_eq!(steps(&app), before, "mode {mode}: no History state");
    }
}
