//! #28524: a ⇧-click line starts with the pen tilt the last stroke ended with and runs to the click's.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::stylus::PenSample;

const Y: f64 = 20.0;

/// An Eraser that erases less the more the pen leans, on an opaque layer.
fn eraser() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 240, "height": 40, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Eraser);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run(
        "tools.setBrush",
        json!({"brush": {
            "size": 10, "hardness": 1.0, "spacing": 0.25, "pressureSize": false, "pressureOpacity": false,
            "smoothing": {"amount": 0.0}, "transfer": {"enabled": true, "opacity": {"control": "penTilt"}},
        }}),
    )
    .unwrap();
    app
}

/// The pen's next reading leans by `tilt` degrees; `None` is a mouse.
fn lean(app: &PhotocraftApp, tilt: Option<f32>) {
    app.stylus.feed.set(tilt.map(|tilt_x| PenSample { tilt_x, ..PenSample::default() }));
}

fn tap(app: &mut PhotocraftApp, x: f64, tilt: Option<f32>, mods: Modifiers) {
    lean(app, tilt);
    tool_event(app, ToolEvent::Down { x, y: Y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y: Y }, mods);
}

/// The alpha left along the line, from just past its first dab to its end.
fn along_line(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    [60, 100, 140, 180, 220].map(|x| surface.rgba(x, Y as i32)[3]).to_vec()
}

#[test]
fn a_shift_line_runs_from_the_last_strokes_tilt_to_the_clicks() {
    let mut app = eraser();
    tap(&mut app, 20.5, Some(0.0), Modifiers::NONE);
    tap(&mut app, 220.5, Some(89.0), Modifiers::SHIFT);
    let line = along_line(&app);
    assert!(line.is_sorted_by(|a, b| a < b), "upright to flat fades out: {line:?}");
    assert!(line[0] < 0.4 && line[4] > 0.8, "from one tilt to the other: {line:?}");

    // A stroke whose tilt changed hands on the tilt it ended with; a mouse click counts as upright.
    let mut app = eraser();
    lean(&app, Some(0.0));
    tool_event(&mut app, ToolEvent::Down { x: 5.5, y: Y, pressure: 1.0 }, Modifiers::NONE);
    lean(&app, Some(80.0));
    tool_event(&mut app, ToolEvent::Move { x: 20.5, y: Y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 20.5, y: Y }, Modifiers::NONE);
    tap(&mut app, 220.5, None, Modifiers::SHIFT);
    let line = along_line(&app);
    assert!(line.is_sorted_by(|a, b| a > b), "flat to a mouse's upright fades in: {line:?}");
    assert!(line[0] > 0.6 && line[4] < 0.1, "from one tilt to the other: {line:?}");
}
