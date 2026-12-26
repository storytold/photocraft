//! #11731: with the Color Sampler tool, ⌘ (Ctrl off the Mac) over one of its points keeps the point: a ⌘-drag that
//! starts on it moves it and leaves the layer. Off a point ⌘ is the temporary Move tool: the drag moves the active
//! layer (History step "Move") and the cursor is the Move tool's. ⌘ with Alt or Shift is not measured and stays the
//! Move tool's. The tool stays the Color Sampler throughout.

use craft::behavior::Cursor;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

const POINT: [f64; 2] = [200.5, 150.5];
const POINT_TO: [f64; 2] = [240.5, 170.5];
const OFF: [f64; 2] = [100.5, 80.5];

/// A 400 x 300 document with a filled layer above the background, one colour sampler at 200,150 and the Color
/// Sampler tool.
fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#3366cc"})).unwrap();
    app.run("view.colorSamplers.add", json!({"x": POINT[0], "y": POINT[1]})).unwrap();
    app.ui.tool = Tool::ColorSampler;
    app.sync_views();
    let v = &mut app.ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    app
}

fn samplers(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    app.session.active().unwrap().color_samplers.clone()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Move { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

fn hover_cursor(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) -> Option<Cursor> {
    tool_event_response(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, mods).cursor
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= 1.0 && (a[1] - b[1]).abs() <= 1.0
}

#[test]
fn command_drag_on_a_point_moves_the_point_not_the_layer() {
    let mut app = document();
    drag(&mut app, POINT, POINT_TO, Modifiers::COMMAND);
    let points = samplers(&app);
    assert_eq!(points.len(), 1, "{points:?}");
    assert!(near(points[0], POINT_TO), "the point went where the drag ended: {points:?}");
    assert_eq!(last_step(&app).as_deref(), Some("Drag Color Sampler"), "no Move step: the layer stays");
    assert_eq!(app.ui.tool, Tool::ColorSampler);
}

#[test]
fn command_drag_off_a_point_moves_the_layer() {
    let mut app = document();
    drag(&mut app, OFF, [OFF[0] + 30.0, OFF[1] + 10.0], Modifiers::COMMAND);
    assert_eq!(last_step(&app).as_deref(), Some("Move"), "the temporary Move tool took the drag");
    let points = samplers(&app);
    assert!(points.len() == 1 && near(points[0], POINT), "no point added or moved: {points:?}");
    assert_eq!(app.ui.tool, Tool::ColorSampler, "the tool stays the Color Sampler");
}

#[test]
fn without_command_a_drag_off_a_point_adds_one() {
    let mut app = document();
    let step = last_step(&app);
    drag(&mut app, OFF, [OFF[0] + 30.0, OFF[1] + 10.0], Modifiers::NONE);
    assert_eq!(samplers(&app).len(), 2, "a new point where the drag ends");
    assert_ne!(last_step(&app).as_deref(), Some("Move"), "the layer stays (last step before: {step:?})");
}

/// ⌘ with Shift or Alt was the Move tool's before ⌘ kept the points, and the reference's is not measured: it stays it.
#[test]
fn command_with_shift_or_alt_on_a_point_is_still_the_move_tool() {
    let mut app = document();
    drag(&mut app, POINT, POINT_TO, Modifiers { shift: true, ..Modifiers::COMMAND });
    assert_eq!(last_step(&app).as_deref(), Some("Move"), "⌘⇧: the temporary Move tool took the drag");
    let points = samplers(&app);
    assert!(points.len() == 1 && near(points[0], POINT), "⌘⇧: the point stays: {points:?}");
    // The Color Sampler's own Alt press on a point deletes it; ⌘⌥ is the Move tool's and keeps it.
    let mut app = document();
    drag(&mut app, POINT, POINT_TO, Modifiers { alt: true, ..Modifiers::COMMAND });
    let points = samplers(&app);
    assert!(points.len() == 1 && near(points[0], POINT), "⌘⌥: the point stays: {points:?}");
}

#[test]
fn command_over_a_point_shows_the_point_target_and_off_one_the_move_cursor() {
    let mut app = document();
    let target = hover_cursor(&mut app, POINT, Modifiers::NONE);
    let own = hover_cursor(&mut app, OFF, Modifiers::NONE);
    assert!(target.is_some() && target != own, "the target over a point, the tool's own cursor off one");
    assert_eq!(hover_cursor(&mut app, POINT, Modifiers::COMMAND), target, "⌘ over the point: the target");
    let off = hover_cursor(&mut app, OFF, Modifiers::COMMAND);
    assert_ne!(off, own, "⌘ off a point is the Move tool's cursor, not the Color Sampler's");
}
