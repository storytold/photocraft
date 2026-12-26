use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use super::LINE_MARQUEE_NO_PIXELS_PREF;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn app(tool: Tool, mode: u8) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app.ui.set_selection_mode(mode);
    app
}

fn click_line(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 18.5, y: 24.5, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 18.5, y: 24.5 }, Modifiers::NONE);
}

#[test]
fn intersecting_without_a_selection_picks_the_row_or_column() {
    for (tool, line, label) in [
        (Tool::SingleRowMarquee, Rect::new(0, 24, 120, 25), "Single Row Marquee"),
        (Tool::SingleColumnMarquee, Rect::new(18, 0, 19, 80), "Single Column Marquee"),
    ] {
        let mut app = app(tool, 3);
        click_line(&mut app);
        let state = app.session.active().unwrap();
        assert_eq!(state.doc.selection.as_ref().unwrap().content_bounds(), line);
        assert_eq!(state.history.undo_label(), Some(label));
        assert_eq!(app.ui.selection_mode(), 3, "the options bar stays in Intersect mode");
    }
}

/// #33061: a click that takes away the last of the selection warns once; the dismissed warning stays closed, and
/// `select.rect` itself only reports the empty result.
#[test]
fn a_click_that_leaves_nothing_selected_warns() {
    // The line at 18 (column) or 24 (row) subtracted from itself, and intersected with the line before it.
    for (tool, mode, x, y) in [(Tool::SingleColumnMarquee, 2, 18, 0), (Tool::SingleRowMarquee, 3, 0, 23)] {
        let (width, height, line) = if tool == Tool::SingleColumnMarquee { (1, 80, "column") } else { (120, 1, "row") };
        for dismissed in [false, true] {
            let mut app = app(tool, mode);
            if dismissed {
                app.session.edit_prefs(|prefs| prefs.dialogs.insert(LINE_MARQUEE_NO_PIXELS_PREF.into(), json!({"skip": true})));
            }
            app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height, "line": line})).unwrap();
            let before = app.session.active().unwrap().history.past_len();
            click_line(&mut app);
            let state = app.session.active().unwrap();
            assert!(state.doc.selection.is_none(), "{tool:?}: nothing is left");
            assert_eq!(state.history.past_len(), before + 1, "{tool:?}: one step");
            let alerts = crate::dialogs::alerts::alerts(&app).len();
            assert_eq!(alerts, usize::from(!dismissed), "{tool:?}, dismissed {dismissed}");
        }

        // A fresh app, with no prompt open and nothing dismissed, so an alert from `select.rect` could not be
        // deduplicated or suppressed.
        let mut app = app(tool, mode);
        let mut subtract = json!({"x": x, "y": y, "width": width, "height": height, "line": line});
        app.run("select.rect", subtract.clone()).unwrap();
        subtract["mode"] = json!("subtract");
        assert_eq!(app.run("select.rect", subtract).unwrap()["noPixels"], true);
        assert!(crate::dialogs::alerts::alerts(&app).is_empty(), "{tool:?}: automation opens no alert");
    }
}

#[test]
fn intersecting_a_selection_restricts_the_row_to_that_selection() {
    let mut app = app(Tool::SingleRowMarquee, 3);
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    click_line(&mut app);
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(10, 24, 30, 25));
    assert_eq!(state.history.undo_label(), Some("Single Row Marquee"));
}

/// #33059: the options bar's Subtract with nothing selected makes the selection a New gesture makes.
#[test]
fn subtracting_without_a_selection_selects_the_shape() {
    let mut column = app(Tool::SingleColumnMarquee, 2);
    click_line(&mut column);
    let mut rectangle = app(Tool::RectMarquee, 2);
    tool_event(&mut rectangle, ToolEvent::Down { x: 20.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut rectangle, ToolEvent::Move { x: 60.0, y: 40.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut rectangle, ToolEvent::Up { x: 60.0, y: 40.0 }, Modifiers::NONE);
    for (app, area, label) in [(column, Rect::new(18, 0, 19, 80), "Single Column Marquee"), (rectangle, Rect::new(20, 10, 60, 40), "Rectangular Marquee")] {
        let state = app.session.active().unwrap();
        assert_eq!(state.doc.selection.as_ref().unwrap().content_bounds(), area);
        assert_eq!(state.history.undo_label(), Some(label));
        assert_eq!(app.ui.selection_mode(), 2, "the options bar stays in Subtract mode");
    }
}
