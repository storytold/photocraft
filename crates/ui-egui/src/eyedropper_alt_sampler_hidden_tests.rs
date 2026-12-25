//! #24864: a Shift+Alt click with a painting tool's Alt eyedropper that adds a colour sampler
//! while Color Samplers are hidden shows them again, as the Color Sampler tool and the Eyedropper's
//! Shift+click do. A click the 10-sampler limit refuses, or one that deletes a sampler, leaves the
//! setting alone.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const SHIFT_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: false };

/// A 400 × 300 red document with the given tool and Color Samplers hidden.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.ui.tool = tool;
    app.ui.analysis.hide_color_samplers = true;
    app.sync_views();
    app
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, SHIFT_ALT);
    tool_event(app, ToolEvent::Up { x, y }, SHIFT_ALT);
}

fn count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().color_samplers.len()
}

#[test]
fn an_added_sampler_shows_hidden_samplers_again() {
    for tool in [Tool::Brush, Tool::Pencil, Tool::Gradient, Tool::PaintBucket, Tool::BackgroundEraser] {
        let mut app = app(tool);
        app.ui.view.extras = false;
        click(&mut app, 199.7, 120.2);
        assert_eq!(count(&app), 1, "{tool:?}: the click added a sampler");
        assert!(!app.ui.analysis.hide_color_samplers, "{tool:?}: a successful add shows Color Samplers again");
        assert!(crate::analysis::canvas::sampler_marks_visible(&app), "{tool:?}: and with Extras off (#33281)");
    }
}

#[test]
fn a_click_the_limit_refuses_keeps_them_hidden() {
    let mut app = app(Tool::Brush);
    for i in 0..10 {
        app.run("view.colorSamplers.add", json!({"x": 10 + i * 20, "y": 10})).unwrap();
    }
    click(&mut app, 200.0, 150.0);
    assert_eq!(count(&app), 10, "nothing added");
    assert!(app.ui.analysis.hide_color_samplers, "nothing was added, so the setting stays");
}

#[test]
fn a_click_that_deletes_a_sampler_keeps_them_hidden() {
    let mut app = app(Tool::Brush);
    app.run("view.colorSamplers.add", json!({"x": 200.5, "y": 150.5})).unwrap();
    click(&mut app, 200.5, 150.5);
    assert_eq!(count(&app), 0, "the click deleted the sampler");
    assert!(app.ui.analysis.hide_color_samplers, "a delete leaves the setting alone");
}

#[test]
fn a_click_off_the_canvas_keeps_them_hidden() {
    let mut app = app(Tool::Brush);
    click(&mut app, -20.0, 50.0);
    assert_eq!(count(&app), 0);
    assert!(app.ui.analysis.hide_color_samplers);
}
