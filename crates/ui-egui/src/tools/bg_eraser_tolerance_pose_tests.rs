//! #18057: a Background Eraser click from the canvas keeps the mouse apart from a pen at full pressure, so Brush Pose
//! gives the mouse its pressure and Tolerance: Pen Pressure follows it, as measured in the reference application.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::stylus::PenSample;

const STRIP: i32 = 8;
const Y: f64 = 72.0;

/// Eight strips whose green moves 20 levels away from the background colour (= strip 0) at each strip, Sampling
/// Background Swatch, Limits Discontiguous, a 101 px hard tip over all of them, and `tolerance`.
fn app(tolerance: f32, pose: Option<(f32, bool)>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8 * STRIP, "height": 144, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Strips"})).unwrap();
    let color = |strip: i32| [200.0 / 255.0, (40 + 20 * strip) as f32 / 255.0, 40.0 / 255.0, 1.0];
    app.session
        .edit("paint", |d, a| {
            let s = d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            for strip in 0..8 {
                s.fill_rect(photocraft_geom::Rect::new(strip * STRIP, 0, (strip + 1) * STRIP, 144), &color(strip));
            }
            Ok(())
        })
        .unwrap();
    app.session.tools.background = color(0);
    app.ui.tool = Tool::BackgroundEraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let brush = &mut app.session.tools.brush;
    (brush.size, brush.hardness, brush.spacing, brush.pressure_size, brush.smoothing.amount) = (101.0, 1.0, 0.25, false, 0.0);
    if let Some((pressure, override_pressure)) = pose {
        (brush.pose.enabled, brush.pose.pressure, brush.pose.override_pressure) = (true, pressure, override_pressure);
    }
    let o = &mut app.ui.tool_options;
    o.bg_sampling = "backgroundSwatch".into();
    o.bg_limits = "discontiguous".into();
    o.bg_tolerance = tolerance;
    o.bg_tolerance_control = "penPressure".into();
    app
}

/// A click at the middle, with a pen at `pen` pressure or the mouse; the strips' alpha after it.
fn click(app: &mut PhotocraftApp, pen: Option<f32>) -> Vec<u8> {
    if let Some(pressure) = pen {
        app.stylus.feed.set(Some(PenSample { pressure, ..PenSample::default() }));
    }
    let x = f64::from(4 * STRIP);
    tool_event(app, ToolEvent::Down { x, y: Y, pressure: pen.unwrap_or(1.0) }, egui::Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x, y: Y }, egui::Modifiers::NONE);
    let st = app.session.active().unwrap();
    let s = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..8).map(|strip| (s.rgba(strip * STRIP + STRIP / 2, Y as i32)[3] * 255.0).round() as u8).collect()
}

/// A mouse click without Brush Pose at `tolerance`: what the posed clicks are measured against.
fn like(tolerance: f32) -> Vec<u8> {
    click(&mut app(tolerance, None), None)
}

#[test]
fn a_posed_mouse_click_erases_with_the_pose_pressure_tolerance() {
    let (quarter, full) = (like(25.0), like(100.0));
    assert_ne!(quarter, full, "the two tolerances erase different strips");
    assert_eq!(click(&mut app(100.0, Some((0.25, false))), None), quarter, "mouse, pose 25 %: like Tolerance 25");
    assert_eq!(click(&mut app(100.0, Some((0.5, false))), None), like(50.0), "mouse, pose 50 %: like Tolerance 50");
}

#[test]
fn a_pen_at_full_pressure_keeps_its_own_pressure_under_pose() {
    let full = like(100.0);
    assert_eq!(click(&mut app(100.0, Some((0.25, false))), Some(1.0)), full, "Override off: the pen's own 1.0");
    assert_eq!(click(&mut app(100.0, Some((0.25, true))), Some(1.0)), like(25.0), "Override on: the pose's 25 %");
    assert_eq!(click(&mut app(100.0, None), None), full, "a mouse without Pose keeps the whole Tolerance");
}
