//! #17824: the History Brush's tip follows pen pressure through its Shape Dynamics while the options
//! bar's Pressure for Size stays off, on first use and after Reset Tool. Other tools' defaults are
//! unchanged.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, handle};
use crate::state::Tool;

const WIDTH: i32 = 200;
const HEIGHT: i32 = 120;
/// The x of a horizontal stroke's two ends, with room for the tip on either side.
const STROKE: [i32; 2] = [40, 160];
const ROW: i32 = 60;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": WIDTH, "height": HEIGHT})).unwrap();
    app.sync_views();
    app
}

/// Run a menu command as the control channel does, then the frame's sync.
fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": id, "params": params}));
    handle(app, &ctx, &req);
    app.sync_views();
}

/// Pick `tool`, and swap its brush in as a frame does.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

/// The live brush, as `brush.get` reports it.
fn brush(app: &mut PhotocraftApp) -> Value {
    app.run("brush.get", json!({})).unwrap()
}

/// Whether the live brush's size follows pen pressure through its Shape Dynamics.
fn pressure_sized(app: &mut PhotocraftApp) -> bool {
    let b = brush(app);
    b["shapeDynamics"]["enabled"].as_bool() == Some(true) && b["shapeDynamics"]["size"]["control"] == "penPressure"
}

#[test]
fn a_first_use_and_reset_tool_give_the_history_brush_a_pressure_sized_tip() {
    let mut app = app();
    pick(&mut app, Tool::HistoryBrush);
    assert!(pressure_sized(&mut app), "first use: {}", brush(&mut app));
    assert_eq!(brush(&mut app)["pressureSize"], false, "Pressure for Size stays off");

    // The dynamics switched off by hand, then Reset Tool.
    app.run("tools.setBrush", json!({"brush": {"size": 41, "shapeDynamics": {"enabled": false}}})).unwrap();
    assert!(!pressure_sized(&mut app), "switched off before the reset");

    invoke(&mut app, "tool.reset", json!({}));

    assert!(pressure_sized(&mut app), "Reset Tool: {}", brush(&mut app));
    assert_eq!(brush(&mut app)["pressureSize"], false, "Pressure for Size stays off");
}

#[test]
fn another_tools_first_use_keeps_its_shape_dynamics_off() {
    let mut app = app();
    pick(&mut app, Tool::CloneStamp);
    assert_eq!(brush(&mut app)["shapeDynamics"]["enabled"], false);
}

/// A white document's open snapshot painted over in black, then one 41 px hard History Brush stroke
/// from that snapshot along `ROW` at `pressure` (none: the mouse). The rows the stroke restores at
/// its middle column and the pixel at the stroke's centre. A row counts when at least a quarter of
/// its pixel is back: the dab's one-pixel anti-aliasing skirt (under 5 %) is not a row.
fn stroke_rows(pressure: Option<f64>, spacing: Option<f32>) -> (usize, [f32; 4]) {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    pick(&mut app, Tool::HistoryBrush);
    if let Some(spacing) = spacing {
        app.session.tools.brush.spacing = spacing;
    }
    let point = |x: i32| match pressure {
        Some(p) => json!([x, ROW, p]),
        None => json!([x, ROW]),
    };
    app.run("paint.historyBrush", json!({"points": [point(STROKE[0]), point(STROKE[1])], "size": 41, "hardness": 100, "snapshot": 0})).unwrap();
    let document = app.session.active().unwrap();
    let layer = document.active_layer.unwrap();
    let surface = document.doc.layer(layer).unwrap().surface().unwrap();
    let middle = WIDTH / 2;
    let rows = (0..HEIGHT).filter(|y| surface.rgba(middle, *y)[0] > 0.25).count();
    (rows, surface.rgba(middle, ROW))
}

#[test]
fn a_lighter_pen_restores_fewer_rows_with_a_history_brush_tip() {
    // Keep the original 10% spacing for the fixed-column measurements.
    // The reference application's rows touched by a 41 px hard tip: 11 at 0.25, 23 at 0.5 and the
    // full size at 1.0; each here within two rows.
    let (quarter, _) = stroke_rows(Some(0.25), Some(0.1));
    let (half, centre) = stroke_rows(Some(0.5), Some(0.1));
    let (full, _) = stroke_rows(Some(1.0), Some(0.1));
    let (mouse, _) = stroke_rows(None, Some(0.1));

    assert!((9..=13).contains(&quarter), "rows at pressure 0.25: {quarter}");
    assert!((21..=25).contains(&half), "rows at pressure 0.5: {half}");
    assert!((39..=43).contains(&full), "rows at pressure 1.0: {full}");
    assert!(quarter < half && half < full, "{quarter}, {half}, {full}");
    assert_eq!(mouse, full, "the mouse paints at full size");
    // Pressure changes the size only: the dab's centre is the source's pixel, not a blend with it.
    assert!(centre[3] > 0.99 && centre[0] > 0.99, "the stroke's centre: {centre:?}");
}

/// With the default 25% spacing the middle column can fall between dabs. Check
/// pressure response there as well as the calibrated widths at 10% spacing.
#[test]
fn the_default_history_brush_spacing_keeps_pressure_control() {
    let (quarter, _) = stroke_rows(Some(0.25), None);
    let (half, centre) = stroke_rows(Some(0.5), None);
    let (full, _) = stroke_rows(Some(1.0), None);
    let (mouse, _) = stroke_rows(None, None);
    assert!(quarter < half && half < full, "{quarter}, {half}, {full}");
    assert_eq!(mouse, full);
    assert!(centre[3] > 0.99 && centre[0] > 0.99, "{centre:?}");
}

/// The outgoing brush's switched-off Shape Dynamics keep their jitter. Turning the dynamics on for
/// the History Brush's pressure-sized tip must not bring that jitter back: its first use gets the
/// same Shape Dynamics as Reset Tool gives it.
#[test]
fn a_first_use_does_not_turn_on_the_outgoing_brushs_retained_jitter() {
    let mut app = app();
    app.run("tools.setBrush", json!({"brush": {"shapeDynamics": {"enabled": false, "size": {"jitter": 0.8}, "angle": {"jitter": 0.5}}}})).unwrap();
    let outgoing = brush(&mut app)["shapeDynamics"].clone();
    assert_eq!(outgoing["enabled"], false);
    assert!(outgoing["size"]["jitter"].as_f64().unwrap_or(0.0) > 0.0, "the outgoing brush keeps its jitter: {outgoing}");

    pick(&mut app, Tool::HistoryBrush);
    assert!(pressure_sized(&mut app), "first use: {}", brush(&mut app));
    let first_use = brush(&mut app)["shapeDynamics"].clone();

    invoke(&mut app, "tool.reset", json!({}));
    let reset = brush(&mut app)["shapeDynamics"].clone();
    assert_eq!(first_use, reset, "first use against Reset Tool");
}
