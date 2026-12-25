//! #28526: a Shift+click line after an Eraser tap starts from the pressure the tap ended with, while the tap's own dab
//! keeps the size of its strongest moment.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;
use photocraft_engine::paint::{Control, Dynamic};

/// The rows of the black column `x` that were erased or restored to red.
fn rows(app: &PhotocraftApp, x: i32) -> usize {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..100).filter(|&y| layer.rgba(x, y)[3] < 1.0 || layer.rgba(x, y)[0] > 0.0).count()
}

/// The rows changed at the tap's centre and a quarter, half and all the way along the line, after a pen tap whose contact has the
/// `(pressure, seconds held)` readings of `tap`, then a Shift+click at full pressure, with
/// `alt` for Erase to History.
fn line_after(tap: &[(f64, f64)], alt: bool) -> [usize; 4] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 300, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let snapshot = app.run("history.newSnapshot", json!({"name": "Red"})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Eraser);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 41, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.shape_dynamics.enabled = true;
    app.session.tools.brush.shape_dynamics.size = Dynamic::controlled(Control::PenPressure);
    app.sync_views();
    testing::shown(&mut app);

    let mut events: Vec<Value> = tap
        .iter()
        .enumerate()
        .map(|(i, (pressure, wait))| json!({"kind": if i == 0 { "down" } else { "move" }, "x": 50, "y": 50, "pressure": pressure, "wait": wait}))
        .collect();
    events.push(json!({"kind": "up", "x": 50, "y": 50}));
    let reply = testing::control(&mut app, "ui.pointer", json!({"events": events}));
    assert_eq!(reply["ok"], true, "{reply}");
    let dab = rows(&app, 50);
    let click = json!([{"kind": "down", "x": 250, "y": 50, "pressure": 1.0}, {"kind": "up", "x": 250, "y": 50}]);
    let reply = testing::control(&mut app, "ui.pointer", json!({"shift": true, "alt": alt, "events": click}));
    assert_eq!(reply["ok"], true, "{reply}");
    [dab, rows(&app, 100), rows(&app, 150), rows(&app, 250)]
}

#[test]
fn a_line_after_an_eraser_tap_starts_from_the_pressure_the_tap_ended_with() {
    // Eased from full pressure to a fifth and held there, then lifted: the lift's lighter readings are not the end.
    let eased = [(1.0, 0.0), (0.6, 0.02), (0.2, 0.2), (0.1, 0.01), (0.02, 0.01)];
    let [dab, quarter, half, end] = line_after(&eased, false);
    assert!(dab >= 40, "the tap's dab has its peak size: {dab}");
    assert!((17..=24).contains(&quarter), "a quarter along, the line is as wide as from a fifth: {quarter}");
    assert!((25..=30).contains(&half), "the reference application has 27 rows at the middle: {half}");
    assert!(end >= 40, "the line ends at the click's pressure: {end}");

    // Pressed harder until the lift: the line is as wide as the click's all along, whatever the pen reads as it lifts.
    let [_, quarter, half, end] = line_after(&[(0.2, 0.02), (1.0, 0.2), (0.5, 0.01), (0.1, 0.01)], false);
    assert!(quarter >= 40 && half >= 40 && end >= 40, "a full-width line: {quarter}, {half}, {end}");

    // Erase to History keeps starting from the tap's peak.
    let [_, quarter, half, end] = line_after(&eased, true);
    assert!(quarter >= 40 && half >= 40 && end >= 40, "a full-width restored line: {quarter}, {half}, {end}");
}
