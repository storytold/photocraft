//! #16793: an Alt + right-drag resize at a zoom other than 100 % sets the fractional diameter it computes
//! (100 + 2 x 50 / 0.52 px at 52 %), not a whole number of pixels.

use craft::behavior::{CancelReason, PointerButton};
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use serde_json::json;

use super::*;
use crate::canvas::testing;

const ALT: Mods = Mods { cmd: false, ctrl: false, alt: true, shift: false };

/// A 400 x 400 white document with the Brush active, at `zoom`.
fn app(zoom: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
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

/// Presses Alt + the secondary button at the document centre and moves `right` screen points in two steps; the
/// button stays down.
fn drag_right(app: &mut PhotocraftApp, right: f32) -> (WindowHost, egui::Pos2) {
    testing::shown(app);
    let host = WindowHost::of(&testing::ctx(app));
    let start = testing::to_screen(app, [200.0, 200.0]);
    host.inject_click(egui::ViewportId::ROOT, start, PointerButton::Secondary, 1, ALT, true);
    settle(app, &host);
    let mut at = start;
    for k in 1..=2 {
        at = start + egui::vec2(right * k as f32 / 2.0, 0.0);
        host.inject_move(egui::ViewportId::ROOT, at, ALT, 0.0);
        settle(app, &host);
    }
    (host, at)
}

/// The whole drag from a brush of `size` px, released.
fn resized(app: &mut PhotocraftApp, size: f64, right: f32) -> f64 {
    app.run("tools.setBrush", json!({"brush": {"size": size}})).unwrap();
    let (host, at) = drag_right(app, right);
    host.inject_release(egui::ViewportId::ROOT, Some(at), Released::Button(PointerButton::Secondary));
    settle(app, &host);
    assert!(!app.brush_resize.active(), "the release ends the resize");
    f64::from(app.session.tools.brush.size)
}

/// Measured: 100 + 2 x 50 / 0.52 = 292.307692... px. The brush's maximum still holds, and a lost pointer puts a fractional
/// start size back as it was, not rounded.
#[test]
fn a_resize_at_52_percent_keeps_the_fractional_diameter() {
    let mut a = app(0.52);
    // The Brush judges each movement on its own, the Pencil measures from the press.
    for tool in [Tool::Pencil, Tool::Brush] {
        a.ui.tool = tool;
        let size = resized(&mut a, 100.0, 50.0);
        assert!((size - 292.307_692).abs() < 0.01, "{tool:?}: 52 %, +50 points from 100 px gives {size}");
    }
    assert_eq!(resized(&mut a, 4000.0, 400.0), f64::from(MAX_BRUSH_SIZE), "the maximum diameter");

    a.run("tools.setBrush", json!({"brush": {"size": 100.5}})).unwrap();
    drag_right(&mut a, 50.0);
    assert_ne!(a.session.tools.brush.size, 100.5, "the drag changed the size");
    let mut resize = std::mem::take(&mut a.brush_resize);
    resize.cancel(&mut a, CancelReason::Blur);
    a.brush_resize = resize;
    assert_eq!(a.session.tools.brush.size, 100.5, "the start size comes back exactly");
}
