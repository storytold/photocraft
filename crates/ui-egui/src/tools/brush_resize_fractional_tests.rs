//! #16793: an Alt + right-drag resize at a zoom other than 100 % sets the fractional diameter it computes
//! (100 + 2 x 50 / 0.52 px at 52 %), not a whole number of pixels; at 100 % the results stay whole. Driven through the
//! canvas with the Brush (which judges each movement on its own) and the Pencil (which measures from the press).

use craft::behavior::{CancelReason, PointerButton};
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Key, Modifiers};
use photocraft_engine::paint::MAX_BRUSH_SIZE;
use serde_json::json;

use super::*;
use crate::canvas::testing;
use photocraft_engine::paint::MAX_BRUSH_SIZE;

const ALT: Mods = Mods { cmd: false, ctrl: false, alt: true, shift: false };

/// A 400 x 400 white document with `tool` active, its brush `size` px, at `zoom`.
fn app(tool: Tool, size: f64, zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": size}})).unwrap();
    app.sync_views();
    let v = &mut app.ui.views[0];
    v.zoom = zoom;
    v.center = [200.0, 200.0];
    v.clear_pending();
    app
}

fn settle(app: &mut PhotocraftApp, host: &WindowHost) {
    for _ in 0..64 {
        testing::frame(app);
        if host.injected_idle() {
            return;
        }
    }
    panic!("the injected input was not taken");
}

/// Presses Alt + the secondary button at the document centre and moves `right` screen points in four steps; the
/// button stays down.
fn drag_right(app: &mut PhotocraftApp, right: f32) -> (WindowHost, egui::Pos2) {
    testing::shown(app);
    let host = WindowHost::of(&testing::ctx(app));
    let start = testing::to_screen(app, [200.0, 200.0]);
    host.inject_click(egui::ViewportId::ROOT, start, PointerButton::Secondary, 1, ALT, true);
    settle(app, &host);
    let mut at = start;
    for k in 1..=4 {
        at = start + egui::vec2(right * k as f32 / 4.0, 0.0);
        host.inject_move(egui::ViewportId::ROOT, at, ALT, 0.0);
        settle(app, &host);
    }
    (host, at)
}

/// The whole drag, released.
fn resized(tool: Tool, size: f64, zoom: f32, right: f32) -> f64 {
    let mut a = app(tool, size, zoom);
    let (host, at) = drag_right(&mut a, right);
    host.inject_release(egui::ViewportId::ROOT, Some(at), Released::Button(PointerButton::Secondary));
    settle(&mut a, &host);
    assert!(!a.brush_resize.active(), "the release ends the resize");
    f64::from(a.session.tools.brush.size)
}

#[test]
fn a_resize_at_52_percent_keeps_the_fractional_diameter() {
    // Measured: 100 + 2 x 50 / 0.52 = 292.307692... px.
    for tool in [Tool::Brush, Tool::Pencil] {
        let size = resized(tool, 100.0, 0.52, 50.0);
        assert!((size - 292.307_692).abs() < 0.01, "{tool:?}: 52 %, +50 points from 100 px gives {size}");
    }
}

#[test]
fn a_resize_at_100_percent_stays_whole_and_keeps_its_limits() {
    for tool in [Tool::Brush, Tool::Pencil] {
        assert_eq!(resized(tool, 100.0, 1.0, 50.0), 200.0, "{tool:?}: 100 %, +50 points from 100 px");
        assert_eq!(resized(tool, 100.0, 0.52, -400.0), 1.0, "{tool:?}: the 1 px minimum");
        assert_eq!(resized(tool, 4000.0, 0.52, 400.0), f64::from(MAX_BRUSH_SIZE), "{tool:?}: the maximum diameter");
    }
}

#[test]
fn escape_keeps_the_fractional_diameter_reached_and_a_lost_pointer_restores_the_start_exactly() {
    // #17615: Escape keeps the values the drag reached; here that is the fractional one.
    let mut a = app(Tool::Brush, 100.0, 0.52);
    drag_right(&mut a, 50.0);
    testing::key(&mut a, Key::Escape, Modifiers::NONE);
    assert!(!a.brush_resize.active(), "Escape ends the resize");
    let size = f64::from(a.session.tools.brush.size);
    assert!((size - 292.307_692).abs() < 0.01, "Escape keeps 292.31 px: {size}");

    // A lost pointer puts a fractional start size back as it was, not rounded.
    let mut a = app(Tool::Brush, 100.5, 0.52);
    drag_right(&mut a, 50.0);
    assert_ne!(a.session.tools.brush.size, 100.5, "the drag changed the size");
    let mut resize = std::mem::take(&mut a.brush_resize);
    resize.cancel(&mut a, CancelReason::Blur);
    a.brush_resize = resize;
    assert_eq!(a.session.tools.brush.size, 100.5, "the start size comes back exactly");
}
