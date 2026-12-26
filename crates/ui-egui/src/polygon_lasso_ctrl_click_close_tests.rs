//! Polygonal Lasso through the real canvas: a Ctrl-click (Cmd on macOS) on an open outline of two or more vertices
//! adds its point as the last vertex and closes the outline into one "Polygonal Lasso" step (#18112). On one vertex it
//! ends the outline (#21652). Ctrl at the first press still sets no point.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn polygon_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 500, "height": 400, "background": "transparent"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::PolygonLasso;
    app
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64, m: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x, y }, m);
}

/// Whether document pixel `(x, y)` ended up selected.
fn selected(app: &PhotocraftApp, x: i32, y: i32) -> bool {
    app.session.active().unwrap().doc.selection.as_ref().is_some_and(|s| s.sample_channel(x, y, 0) > 0.5)
}

fn steps(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

/// Two vertices, then a Ctrl-click: the outline closes at once into the triangle through the Ctrl-click's point.
#[test]
fn a_ctrl_click_closes_the_outline_at_its_point() {
    let mut app = polygon_app();
    let (before, _) = steps(&app);
    click(&mut app, 100.0, 100.0, Modifiers::NONE);
    click(&mut app, 300.0, 100.0, Modifiers::NONE);
    click(&mut app, 300.0, 300.0, Modifiers::COMMAND);
    assert!(!app.canvas_tools.selection.outline_open(), "the Ctrl-click closes");
    assert_eq!(steps(&app), (before + 1, Some("Polygonal Lasso".to_owned())), "one Polygonal Lasso step");
    assert!(selected(&app, 280, 200), "inside the triangle through the Ctrl-click's point");
    assert!(!selected(&app, 150, 250), "outside the triangle");
}

/// #21652: with one vertex set, where the pointer shows the close cursor, a Ctrl-click ends the outline and adds no
/// vertex. A New outline deselects in one step; an Add one, or one with nothing selected, records nothing.
#[test]
fn a_ctrl_click_on_one_vertex_ends_the_outline() {
    for (selection, first, deselects) in [(true, Modifiers::NONE, true), (true, Modifiers::SHIFT, false), (false, Modifiers::NONE, false)] {
        let case = format!("selection {selection}, first click with {first:?}");
        let mut app = polygon_app();
        if selection {
            app.run("select.rect", json!({"x": 350, "y": 250, "width": 100, "height": 100})).unwrap();
        }
        let (before, label) = steps(&app);
        click(&mut app, 100.0, 100.0, first);
        assert!(app.canvas_tools.selection.outline_open(), "{case}: the first click opens an outline");
        click(&mut app, 300.0, 100.0, Modifiers::COMMAND);
        assert!(!app.canvas_tools.selection.outline_open(), "{case}: the Ctrl-click ends it");
        assert_eq!(selected(&app, 400, 300), selection && !deselects, "{case}: the selection");
        let expected = if deselects { (before + 1, Some("Deselect".to_owned())) } else { (before, label) };
        assert_eq!(steps(&app), expected, "{case}: the history");
    }
}

/// Ctrl at the very first press sets no point: no outline opens and nothing is recorded.
#[test]
fn ctrl_at_the_first_press_sets_no_point() {
    let mut app = polygon_app();
    let before = steps(&app);
    click(&mut app, 100.0, 100.0, Modifiers::COMMAND);
    assert!(!app.canvas_tools.selection.outline_open(), "no outline opens");
    assert_eq!(steps(&app), before, "nothing is recorded");
}
