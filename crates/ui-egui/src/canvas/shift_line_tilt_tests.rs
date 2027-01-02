//! #28524: a ⇧-click line starts with the pen tilt the last stroke ended with and runs to the click's.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::stylus::PenSample;

const Y: f64 = 20.0;

/// #7819: releasing an unsmoothed brush or eraser only needs the last sample
/// for the next Shift-click, even if a long stroke preceded it.
#[test]
fn unsmoothed_stroke_end_reads_only_the_release_sample() {
    use crate::stylus::STROKE_POINT_READS;

    let mut app = eraser();
    for tool in [Tool::Brush, Tool::Eraser] {
        let mut points = vec![[4.5, 10.5, 1.0]; 8192];
        points.push([29.5, 15.5, 0.25]);
        let d = super::PaintStroke::new(tool, [4.5, 10.5], points, craft::keymap::Mods::NONE, tool == Tool::Eraser);
        for (enabled, amount) in [(true, 0.0), (false, 0.75)] {
            let smoothing = photocraft_paint::Smoothing { enabled, amount, ..Default::default() };
            STROKE_POINT_READS.set(0);
            super::set_stroke_end(&mut app, &d, Some(&smoothing));
            assert_eq!(STROKE_POINT_READS.get(), 1, "{tool:?}");
            assert_eq!(app.last_stroke_end.unwrap().1, [29.5, 15.5, 0.25]);
        }
    }
}

#[test]
fn streamed_stroke_end_matches_the_last_smoothed_point() {
    let mut app = eraser();
    let points = vec![[4.5, Y, 0.25], [110.5, Y, 0.5], [190.5, Y, 0.75], [190.5, Y, 1.0]];
    let d = super::PaintStroke::new(Tool::Brush, [4.5, Y], points, craft::keymap::Mods::NONE, false);
    app.stylus.begin_stroke();
    for t in [16.0, 32.0, 32.0] {
        app.stylus.repeat_point(t);
    }
    let raw: Vec<_> = d.points.iter().enumerate().map(|(i, p)| app.stylus.stroke_point(i, p)).collect();
    for (pulled_string, catch_up_on_end) in [(false, false), (false, true), (true, true)] {
        let smoothing = photocraft_paint::Smoothing { amount: 0.5, pulled_string, catch_up_on_end, ..Default::default() };
        let expected = photocraft_paint::dynamics::smooth_points(&smoothing, app.point_zoom(), &raw);
        assert_eq!(super::brush_end(&app, &d, Some(&smoothing)), expected.last().copied());
    }
}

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
