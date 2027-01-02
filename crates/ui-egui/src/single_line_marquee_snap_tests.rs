//! #18173: with snapping on, a Single Row / Single Column Marquee click acts on the line under the
//! pointer. The selection's edges are no snap target for these tools, so a click on the last
//! selected line no longer lands on the line beside it (more on the box marquees: `marquee_selection_snap_tests`).

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const W: u32 = 800;
const H: u32 = 600;

fn line(tool: Tool, at: u32, mode: &str) -> serde_json::Value {
    match tool {
        Tool::SingleRowMarquee => json!({"x": 0, "y": at, "width": W, "height": 1, "line": "row", "mode": mode, "antiAlias": false}),
        Tool::SingleColumnMarquee => json!({"x": at, "y": 0, "width": 1, "height": H, "line": "column", "mode": mode, "antiAlias": false}),
        _ => panic!("line tool required"),
    }
}

/// Lines 149 and 449 selected with `tool`, snapping on (View › Snap's default).
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": W, "height": H})).unwrap();
    app.run("select.rect", line(tool, 149, "replace")).unwrap();
    app.run("select.rect", line(tool, 449, "add")).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.set_selection_mode(tool, 0);
    app.ui.extras.snap = true;
    app
}

/// The click point on line `at + 0.5` of `tool`, away from the other axis' edges.
fn point(tool: Tool, at: f64) -> [f64; 2] {
    if tool == Tool::SingleRowMarquee { [300.0, at] } else { [at, 300.0] }
}

fn click(app: &mut PhotocraftApp, p: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, mods);
}

/// Whether line `at` of `tool` is selected (sampled in its middle).
fn has(app: &PhotocraftApp, tool: Tool, at: i32) -> bool {
    let (x, y) = if tool == Tool::SingleRowMarquee { (300, at) } else { (at, 300) };
    app.session.active().unwrap().doc.selection.as_ref().is_some_and(|s| s.sample_channel(x, y, 0) > 0.5)
}

/// The selected lines among those a wrong snap could touch.
fn lines(app: &PhotocraftApp, tool: Tool) -> Vec<i32> {
    [147, 148, 149, 150, 151, 447, 448, 449, 450, 451].into_iter().filter(|&at| has(app, tool, at)).collect()
}

const LINE_TOOLS: [Tool; 2] = [Tool::SingleColumnMarquee, Tool::SingleRowMarquee];

/// How a click combines with the selection does not change where it snaps, so one bar mode, one modifier and a plain click.
#[test]
fn a_click_selects_the_line_under_the_pointer() {
    for tool in LINE_TOOLS {
        let mut app = app(tool);
        app.ui.tool_options.set_selection_mode(tool, 3);
        click(&mut app, point(tool, 449.5), Modifiers::NONE);
        assert_eq!(lines(&app, tool), [449], "{tool:?}, Intersect: the line under the pointer, not line 450");

        let mut app = self::app(tool);
        click(&mut app, point(tool, 148.5), Modifiers::SHIFT);
        assert_eq!(lines(&app, tool), [148, 149, 449], "{tool:?}: Shift-click adds line 148, not line 149");
        click(&mut app, point(tool, 448.5), Modifiers::NONE);
        assert_eq!(lines(&app, tool), [448], "{tool:?}: a click on line 448 selects it, not line 449 or 450");
    }
}

/// #28094: nor do the box marquees snap to it, at the press either.
#[test]
fn the_rectangular_marquee_starts_beside_the_selection_edge() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": W, "height": H})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app.ui.extras.snap = true;
    app.ui.tool = Tool::RectMarquee;
    let m = Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 203.0, y: 150.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 240.0, y: 170.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 280.0, y: 190.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 280.0, y: 190.0 }, m);
    let got = app.session.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    assert!((202..=204).contains(&got.x0), "the box starts where pressed, not on the old selection's edge at 200: {got:?}");
}

/// With Command held the line marquees hand the press to the Move stand-in. With two layers selected it moves them
/// whole, so the selection's edges are a target again, as they are for the Move tool.
#[test]
fn the_command_move_stand_in_still_snaps_to_the_selection() {
    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::NONE };
    let mut app = app(Tool::SingleRowMarquee);
    let background = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    for tool in LINE_TOOLS {
        h.state_mut().ui.tool = tool;
        assert!(!super::options(h.state(), None).selection, "{tool:?}: the line marquee itself does not snap to the selection");
    }
    h.event(egui::Event::ModifiersChanged(command));
    h.run_steps(2);
    for tool in LINE_TOOLS {
        h.state_mut().ui.tool = tool;
        assert!(super::options(h.state(), None).selection, "{tool:?}: the Command layer move snaps to the selection");
    }
}

/// Command pressed during a line drag leaves the gesture with the marquee, so the selection stays out of the targets
/// until the release: the press, not the live modifiers, decides.
#[test]
fn command_pressed_during_a_line_drag_keeps_the_selection_out() {
    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::NONE };
    let mut app = app(Tool::SingleColumnMarquee);
    for tool in LINE_TOOLS {
        app.ui.tool = tool;
        let [x, y] = point(tool, 300.5);
        let [to_x, to_y] = point(tool, 320.5);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, command);
        assert!(!super::options(&app, None).selection, "{tool:?}: the marquee's drag still leaves the selection out");
        tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, command);
    }
}

/// A Command drag pressed outside the selection goes to the Move stand-in, which drags the layer and takes the selection
/// along (#27053). That selection stays out of the targets after Command is let go before the release: the stand-in's
/// press, not the live modifiers, decides what the drag moves. (Inside it, the marquee drags the pixels itself.)
#[test]
fn a_command_drag_keeps_the_selection_it_takes_along_out_after_command_is_released() {
    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::NONE };
    let tool = Tool::SingleRowMarquee;
    let mut app = app(tool);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#b01020"})).unwrap();
    // The press lands on the locked Background: it drags the active layer only without a pick.
    app.ui.tool_options.move_auto_select = false;
    let [x, y] = point(tool, 300.5);
    let [to_x, to_y] = [x, y + 20.0];
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, command);
    tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, command);
    assert!(app.canvas_tools.mover.has_active_press() && app.move_mods.takes_selection(), "{tool:?}: the stand-in drags the layer and the selection");
    assert!(!super::options(&app, None).selection, "{tool:?}: with Command held the drag leaves its selection out");
    tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, Modifiers::NONE);
    assert!(!super::options(&app, None).selection, "{tool:?}: Command let go, the drag still leaves its selection out");
    tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, Modifiers::NONE);
}
