//! #18174: plain New-mode clicks on selected lines deselect; other gestures keep their route.

use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const W: u32 = 300;
const H: u32 = 200;

fn line(tool: Tool, at: u32, mode: &str) -> serde_json::Value {
    match tool {
        Tool::SingleRowMarquee => json!({"x": 0, "y": at, "width": W, "height": 1, "line": "row", "mode": mode, "antiAlias": false}),
        Tool::SingleColumnMarquee => json!({"x": at, "y": 0, "width": 1, "height": H, "line": "column", "mode": mode, "antiAlias": false}),
        _ => panic!("line tool required"),
    }
}

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": W, "height": H})).unwrap();
    app.run("select.rect", line(tool, 30, "replace")).unwrap();
    app.run("select.rect", line(tool, 70, "add")).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.set_selection_mode(tool, 0);
    app.ui.extras.snap = false;
    // The selection's contextual task bar (#16752) hangs under the selection and would take the presses below.
    app.ui.panels.context_task_bar = false;
    app
}

fn point(tool: Tool, at: f64) -> [f64; 2] {
    if tool == Tool::SingleRowMarquee { [150.0, at] } else { [at, 100.0] }
}

fn history(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn mask(app: &PhotocraftApp) -> Vec<f32> {
    let doc = &app.session.active().unwrap().doc;
    photocraft_algo::selection::mask_from_surface(doc.selection.as_ref(), doc.bounds())
}

fn click(app: &mut PhotocraftApp, tool: Tool, at: f64, mods: Modifiers) {
    crate::canvas::testing::click(app, point(tool, at), mods);
}

#[test]
fn plain_selected_line_click_deselects_once_and_undo_restores_both_lines() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        let selected = mask(&app);
        let before = history(&app).0;
        click(&mut app, tool, 70.5, Modifiers::NONE);
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{tool:?}: deselected");
        assert_eq!(history(&app), (before + 1, Some("Deselect".into())));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(mask(&app), selected, "{tool:?}: one Undo restores both lines");
    }
}

/// A click on a lone selected line at 100% zoom deselects. Unlike a wider hard rectangle (#18123),
/// a one-pixel line uses the unshifted hit test (#33023).
#[test]
fn a_lone_selected_line_at_100_percent_deselects() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        app.run("select.rect", line(tool, 70, "replace")).unwrap();
        crate::canvas::testing::shown(&mut app);
        let i = app.session.active_index().unwrap();
        app.ui.views[i].zoom = 1.0;
        crate::canvas::testing::shown(&mut app);
        assert_eq!(app.current_zoom(), 1.0, "{tool:?}: the delivered gesture uses 100% zoom");
        assert!(
            app.session.active().unwrap().doc.selection.as_ref().unwrap().known_solid_selection().is_some(),
            "a lone hard-edged single line is the solid selection exempted from the hit-test shift"
        );
        let selected = mask(&app);
        let before = history(&app).0;
        click(&mut app, tool, 70.5, Modifiers::NONE);
        assert_eq!(app.current_zoom(), 1.0, "the delivered click ran at 100% zoom");
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{tool:?}: deselected");
        assert_eq!(history(&app), (before + 1, Some("Deselect".into())));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(mask(&app), selected, "{tool:?}: one Undo restores the lone line");
    }
}

#[test]
fn click_on_an_unselected_line_still_replaces_the_selection() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut actual = app(tool);
        let before = history(&actual).0;
        click(&mut actual, tool, 110.5, Modifiers::NONE);
        let mut expected = app(tool);
        expected.run("select.rect", line(tool, 110, "replace")).unwrap();
        assert_eq!(mask(&actual), mask(&expected), "{tool:?}: replacement line");
        assert_eq!(history(&actual).0, before + 1);
        assert_eq!(history(&actual).1, history(&expected).1);
    }
}

#[test]
fn a_line_crossing_a_partial_selection_keeps_selecting_the_line() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let other = if tool == Tool::SingleRowMarquee { Tool::SingleColumnMarquee } else { Tool::SingleRowMarquee };
        let mut actual = app(other);
        actual.ui.tool = tool;
        let at = if tool == Tool::SingleRowMarquee { 100.5 } else { 150.5 };
        // The press intersects the old selection, but the requested full row/column is not selected.
        let p = if tool == Tool::SingleRowMarquee { [70.5, at] } else { [at, 70.5] };
        crate::canvas::testing::click(&mut actual, p, Modifiers::NONE);
        let mut expected = app(other);
        expected.run("select.rect", line(tool, at.floor() as u32, "replace")).unwrap();
        assert_eq!(mask(&actual), mask(&expected));
        assert_eq!(history(&actual).1, history(&expected).1);
    }
}

#[test]
fn modified_clicks_and_other_bar_modes_keep_the_existing_combination() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        for (bar, mods, mode) in [
            (0, Modifiers::SHIFT, "add"),
            (0, Modifiers::ALT, "subtract"),
            (1, Modifiers::NONE, "add"),
            (2, Modifiers::NONE, "subtract"),
            (3, Modifiers::NONE, "intersect"),
        ] {
            let mut actual = app(tool);
            actual.ui.tool_options.set_selection_mode(tool, bar);
            click(&mut actual, tool, 70.5, mods);
            let mut expected = app(tool);
            expected.run("select.rect", line(tool, 70, mode)).unwrap();
            assert_eq!(mask(&actual), mask(&expected), "{tool:?}, bar={bar}, {mods:?}");
            assert_eq!(history(&actual).1, history(&expected).1, "the line tool still names History");
        }
    }
}

#[test]
fn a_plain_drag_from_inside_still_moves_both_lines() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        let before = history(&app).0;
        let [x, y] = point(tool, 70.5);
        let [to_x, to_y] = point(tool, 100.5);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, Modifiers::NONE);
        assert_eq!(history(&app), (before + 1, Some("Move Selection".into())));
        let got = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        let expected = if tool == Tool::SingleRowMarquee { Rect::new(0, 60, W as i32, 101) } else { Rect::new(60, 0, 101, H as i32) };
        assert_eq!(got, expected, "{tool:?}: both lines moved by 30px");
    }
}

/// #33023: at 100% zoom a drag from a lone selected line moves it in both directions; a press one
/// pixel beside it places a new line.
#[test]
fn a_drag_from_a_lone_line_at_100_percent_moves_it() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        for (press, moves) in [(69.5, false), (70.5, true), (71.5, false)] {
            let mut app = app(tool);
            app.run("select.rect", line(tool, 70, "replace")).unwrap();
            crate::canvas::testing::shown(&mut app);
            let i = app.session.active_index().unwrap();
            app.ui.views[i].zoom = 1.0;
            crate::canvas::testing::shown(&mut app);
            let before = history(&app).0;
            let [x, y] = point(tool, press);
            tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
            tool_event(&mut app, ToolEvent::Move { x: x + 30.0, y: y + 20.0, pressure: 1.0 }, Modifiers::NONE);
            tool_event(&mut app, ToolEvent::Up { x: x + 30.0, y: y + 20.0 }, Modifiers::NONE);
            assert_eq!(app.current_zoom(), 1.0);
            let got = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
            let row = tool == Tool::SingleRowMarquee;
            let (label, start) = match (moves, row) {
                (true, true) => ("Move Selection", (30, 90)),
                (true, false) => ("Move Selection", (100, 20)),
                (false, true) => ("Single Row Marquee", (0, (press + 20.0) as i32)),
                (false, false) => ("Single Column Marquee", ((press + 30.0) as i32, 0)),
            };
            assert_eq!((got.x0, got.y0), start, "{tool:?}, press at {press}");
            assert_eq!(if row { got.height() } else { got.width() }, 1, "{tool:?}: still one line");
            assert_eq!(history(&app), (before + 1, Some(label.into())), "{tool:?}, press at {press}");
        }
    }
}

/// A drag of a selected line away and back to its start is a drag, not a click: the marquee
/// reports it as it reports a click, which deselected; it now moves nothing and keeps the selection.
#[test]
fn a_drag_away_and_back_keeps_the_selection() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        let selected = mask(&app);
        let before = history(&app);
        let [x, y] = point(tool, 70.5);
        let [away_x, away_y] = point(tool, 110.5);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: away_x, y: away_y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x, y }, Modifiers::NONE);
        assert!(app.session.active().unwrap().doc.selection.is_some(), "{tool:?}: still selected");
        assert_eq!(mask(&app), selected, "{tool:?}: both lines where they were");
        assert_eq!(history(&app), before, "{tool:?}: no History step");
    }
}

/// A click on a lone selected line that snaps to a guide a few pixels away selects the guide's
/// line instead of deselecting: only a commit on the selected line itself deselects.
#[test]
fn a_click_that_snaps_to_another_line_selects_that_line() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut snapped = app(tool);
        snapped.run("select.rect", line(tool, 70, "replace")).unwrap();
        let orientation = if tool == Tool::SingleRowMarquee { "horizontal" } else { "vertical" };
        snapped.run("view.newGuide", json!({"orientation": orientation, "position": 73})).unwrap();
        snapped.ui.extras.snap = true;
        crate::canvas::testing::shown(&mut snapped);
        let i = snapped.session.active_index().unwrap();
        snapped.ui.views[i].zoom = 1.0;
        crate::canvas::testing::shown(&mut snapped);
        click(&mut snapped, tool, 70.5, Modifiers::NONE);
        let mut on_70 = app(tool);
        on_70.run("select.rect", line(tool, 70, "replace")).unwrap();
        assert!(snapped.session.active().unwrap().doc.selection.is_some(), "{tool:?}: the snapped line is selected, not deselected");
        assert_ne!(mask(&snapped), mask(&on_70), "{tool:?}: the selection moved to the guide's line");
    }
}

#[test]
fn a_lone_line_at_one_hundred_percent_keeps_real_and_returning_drags() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        for return_to_press in [false, true] {
            let mut actual = app(tool);
            actual.run("select.rect", line(tool, 30, "replace")).unwrap();
            crate::canvas::testing::shown(&mut actual);
            let i = actual.session.active_index().unwrap();
            actual.ui.views[i].zoom = 1.0;
            crate::canvas::testing::shown(&mut actual);
            assert_eq!(actual.current_zoom(), 1.0);
            let [x, y] = point(tool, 30.5);
            let [to_x, to_y] = point(tool, 60.5);
            tool_event(&mut actual, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
            assert_eq!(actual.current_zoom(), 1.0, "the delivered press ran at 100% zoom");
            tool_event(&mut actual, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, Modifiers::NONE);
            let [x, y] = if return_to_press { [x, y] } else { [to_x, to_y] };
            tool_event(&mut actual, ToolEvent::Up { x, y }, Modifiers::NONE);
            assert_eq!(actual.current_zoom(), 1.0, "the delivered drag stayed at 100% zoom");
            let mut expected = app(tool);
            expected.run("select.rect", line(tool, if return_to_press { 30 } else { 60 }, "replace")).unwrap();
            assert_eq!(mask(&actual), mask(&expected), "{tool:?}: the drag keeps its line");
            assert_ne!(history(&actual).1.as_deref(), Some("Deselect"), "a drag does not become a click when it returns");
        }
    }
}

#[test]
fn a_lone_line_jittered_click_at_one_hundred_percent_still_deselects() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        app.run("select.rect", line(tool, 30, "replace")).unwrap();
        crate::canvas::testing::shown(&mut app);
        let i = app.session.active_index().unwrap();
        app.ui.views[i].zoom = 1.0;
        crate::canvas::testing::shown(&mut app);
        assert_eq!(app.current_zoom(), 1.0);
        let [x, y] = point(tool, 30.5);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        assert_eq!(app.current_zoom(), 1.0, "the delivered press ran at 100% zoom");
        let (x, y) = (x + 0.2, y - 0.3);
        tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x, y }, Modifiers::NONE);
        assert_eq!(app.current_zoom(), 1.0, "the delivered jittered click stayed at 100% zoom");
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{tool:?}: subpixel jitter is still a click");
        assert_eq!(history(&app).1.as_deref(), Some("Deselect"));
    }
}
