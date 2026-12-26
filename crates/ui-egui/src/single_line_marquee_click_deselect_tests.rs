//! #18174: plain New-mode clicks on selected lines deselect; other gestures keep their route.

use egui::Modifiers;
use photocraft_engine::Session;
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

/// A document with the lines 30 and 70 of `tool` selected.
fn two_lines(tool: Tool) -> Session {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": W, "height": H})).unwrap();
    session.execute("select.rect", line(tool, 30, "replace")).unwrap();
    session.execute("select.rect", line(tool, 70, "add")).unwrap();
    session
}

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(two_lines(tool), Default::default());
    app.sync_views();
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

fn history(session: &Session) -> (usize, Option<String>) {
    let history = &session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

fn mask(session: &Session) -> Vec<f32> {
    let doc = &session.active().unwrap().doc;
    photocraft_algo::selection::mask_from_surface(doc.selection.as_ref(), doc.bounds())
}

fn click(app: &mut PhotocraftApp, tool: Tool, at: f64, mods: Modifiers) {
    crate::canvas::testing::click(app, point(tool, at), mods);
}

#[test]
fn plain_selected_line_click_deselects_once_and_undo_restores_both_lines() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        let selected = mask(&app.session);
        let before = history(&app.session).0;
        click(&mut app, tool, 70.5, Modifiers::NONE);
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{tool:?}: deselected");
        assert_eq!(history(&app.session), (before + 1, Some("Deselect".into())));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(mask(&app.session), selected, "{tool:?}: one Undo restores both lines");
    }
}

/// A click on a lone selected line at 100% zoom, where a hard rectangle's hit test is shifted one
/// pixel (#18123), deselects.
#[test]
fn a_lone_selected_line_at_100_percent_deselects() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        app.run("select.rect", line(tool, 70, "replace")).unwrap();
        crate::canvas::testing::shown(&mut app);
        let i = app.session.active_index().unwrap();
        app.ui.views[i].zoom = 1.0;
        crate::canvas::testing::shown(&mut app);
        assert_eq!(app.current_zoom(), 1.0, "{tool:?}: the zoom with the shifted hit test");
        let before = history(&app.session).0;
        click(&mut app, tool, 70.5, Modifiers::NONE);
        assert!(app.session.active().unwrap().doc.selection.is_none(), "{tool:?}: deselected");
        assert_eq!(history(&app.session), (before + 1, Some("Deselect".into())));
    }
}

#[test]
fn click_on_an_unselected_line_still_replaces_the_selection() {
    let tool = Tool::SingleRowMarquee;
    let mut actual = app(tool);
    let before = history(&actual.session).0;
    click(&mut actual, tool, 110.5, Modifiers::NONE);
    let mut expected = two_lines(tool);
    expected.execute("select.rect", line(tool, 110, "replace")).unwrap();
    assert_eq!(mask(&actual.session), mask(&expected), "{tool:?}: replacement line");
    assert_eq!(history(&actual.session).0, before + 1);
    assert_eq!(history(&actual.session).1, history(&expected).1);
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
        let mut expected = two_lines(other);
        expected.execute("select.rect", line(tool, at.floor() as u32, "replace")).unwrap();
        assert_eq!(mask(&actual.session), mask(&expected));
        assert_eq!(history(&actual.session), history(&expected));
    }
}

#[test]
fn modified_clicks_and_other_bar_modes_keep_the_existing_combination() {
    // Shift or Alt at the press and each bar mode alone keep the click from deselecting.
    let (row, column) = (Tool::SingleRowMarquee, Tool::SingleColumnMarquee);
    let cases = [
        (row, 0, Modifiers::SHIFT, "add"),
        (column, 0, Modifiers::ALT, "subtract"),
        (column, 1, Modifiers::NONE, "add"),
        (row, 2, Modifiers::NONE, "subtract"),
        (column, 3, Modifiers::NONE, "intersect"),
    ];
    for (tool, bar, mods, mode) in cases {
        let mut actual = app(tool);
        actual.ui.tool_options.set_selection_mode(tool, bar);
        click(&mut actual, tool, 70.5, mods);
        let mut expected = two_lines(tool);
        expected.execute("select.rect", line(tool, 70, mode)).unwrap();
        assert_eq!(mask(&actual.session), mask(&expected), "{tool:?}, bar={bar}, {mods:?}");
        assert_eq!(history(&actual.session), history(&expected), "one step, still named after the line tool");
    }
}

#[test]
fn a_plain_drag_from_inside_still_moves_both_lines() {
    let tool = Tool::SingleColumnMarquee;
    let mut app = app(tool);
    let before = history(&app.session).0;
    let [x, y] = point(tool, 70.5);
    let [to_x, to_y] = point(tool, 100.5);
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, Modifiers::NONE);
    assert_eq!(history(&app.session), (before + 1, Some("Move Selection".into())));
    let got = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    assert_eq!(got, Rect::new(60, 0, 101, H as i32), "{tool:?}: both lines moved by 30px");
}

/// #33023: at 100% zoom a drag from a lone selected line moves it in both directions; a press one
/// pixel beside it places a new line.
#[test]
fn a_drag_from_a_lone_line_at_100_percent_moves_it() {
    for tool in [Tool::SingleRowMarquee, Tool::SingleColumnMarquee] {
        let mut app = app(tool);
        for (press, moves) in [(69.5, false), (70.5, true), (71.5, false)] {
            app.run("select.rect", line(tool, 70, "replace")).unwrap();
            crate::canvas::testing::shown(&mut app);
            let i = app.session.active_index().unwrap();
            app.ui.views[i].zoom = 1.0;
            crate::canvas::testing::shown(&mut app);
            let before = history(&app.session).0;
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
            assert_eq!(history(&app.session), (before + 1, Some(label.into())), "{tool:?}, press at {press}");
        }
    }
}

/// A drag of a selected line away and back to its start is a drag, not a click: the marquee
/// reports it as it reports a click, which deselected; it now moves nothing and keeps the selection.
#[test]
fn a_drag_away_and_back_keeps_the_selection() {
    let tool = Tool::SingleRowMarquee;
    let mut app = app(tool);
    let selected = mask(&app.session);
    let before = history(&app.session);
    let [x, y] = point(tool, 70.5);
    let [away_x, away_y] = point(tool, 110.5);
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: away_x, y: away_y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x, y }, Modifiers::NONE);
    assert!(app.session.active().unwrap().doc.selection.is_some(), "{tool:?}: still selected");
    assert_eq!(mask(&app.session), selected, "{tool:?}: both lines where they were");
    assert_eq!(history(&app.session), before, "{tool:?}: no History step");
}

/// A click on a lone selected line that snaps to a guide a few pixels away selects the guide's
/// line instead of deselecting: only a commit on the selected line itself deselects.
#[test]
fn a_click_that_snaps_to_another_line_selects_that_line() {
    let tool = Tool::SingleColumnMarquee;
    let mut snapped = app(tool);
    snapped.run("select.rect", line(tool, 70, "replace")).unwrap();
    snapped.run("view.newGuide", json!({"orientation": "vertical", "position": 73})).unwrap();
    snapped.ui.extras.snap = true;
    crate::canvas::testing::shown(&mut snapped);
    let i = snapped.session.active_index().unwrap();
    snapped.ui.views[i].zoom = 1.0;
    crate::canvas::testing::shown(&mut snapped);
    let before = history(&snapped.session).0;
    click(&mut snapped, tool, 70.5, Modifiers::NONE);
    let mut on_guide = two_lines(tool);
    on_guide.execute("select.rect", line(tool, 73, "replace")).unwrap();
    assert!(snapped.session.active().unwrap().doc.selection.is_some(), "{tool:?}: the snapped line is selected, not deselected");
    assert_eq!(mask(&snapped.session), mask(&on_guide), "{tool:?}: the selection moved to the guide's line");
    assert_eq!(history(&snapped.session), (before + 1, Some("Single Column Marquee".into())), "{tool:?}: one step");
}
