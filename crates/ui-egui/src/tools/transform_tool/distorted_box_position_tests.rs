//! X and Y of Free Transform's options bar while the box is distorted on the canvas: a centred reference point is the
//! mean of the four corners, not where the diagonals cross (#27205). The numbers were measured in the reference
//! application.

use craft::behavior::kurbo::Point;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 900 x 600 document with a filled layer at `rect` (x, y, width, height) and the transform `command` open on it.
pub(super) fn opened(rect: [i32; 4], command: &str) -> AppHarness {
    opened_at(rect, command, 72)
}

pub(super) fn opened_at(rect: [i32; 4], command: &str, resolution: u32) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1400.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 900, "height": 600, "resolution": resolution})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.extras.snap = false;
        app
    });
    // The Properties panel has fields of the same names.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    h
}

/// A mouse drag on the canvas between two document points.
pub(super) fn drag(h: &mut AppHarness, from: [f64; 2], to: [f64; 2]) {
    let view = active_view(h.state()).unwrap();
    let [from, to] = [from, to].map(|[x, y]| view.to_screen(Point::new(x, y)));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for t in [0.5, 1.0] {
        h.event(Event::PointerMoved(from.lerp(to, t)));
        h.run_steps(1);
    }
    h.event(button(to, false));
    h.run_steps(3);
}

/// The options bar shows `x` and `y`, and the box has the corners `quad`.
fn assert_shows(h: &AppHarness, [x, y]: [f64; 2], quad: [[f64; 2]; 4], what: &str) {
    let corners = h.state().ui.transform.as_ref().expect("the box stays open").quad_array();
    assert!(corners.iter().flatten().zip(quad.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.02), "{what}: the corners are {corners:?}");
    let shown = ["X position", "Y position"].map(|label| {
        let value = h.get_by_label(label).value().unwrap_or_default();
        // The decimal mark is the system's.
        let number: String = value.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect();
        number.replace(',', ".").parse::<f64>().unwrap_or_else(|_| panic!("{label} shows {value:?}"))
    });
    assert!((shown[0] - x).abs() < 0.03 && (shown[1] - y).abs() < 0.03, "{what}: X and Y show {shown:?}, not {x} / {y}");
}

#[test]
fn a_distort_drag_shows_the_mean_of_the_corners() {
    let mut h = opened([100, 100, 700, 400], "edit.transform.distort");
    drag(&mut h, [100.0, 100.0], [200.0, 150.0]);
    assert_shows(&h, [475.0, 312.5], [[200.0, 150.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]], "Distort");
}

#[test]
fn a_perspective_drag_shows_the_mean_of_the_corners() {
    let mut h = opened([100, 100, 700, 400], "edit.transform.perspective");
    drag(&mut h, [100.0, 100.0], [200.0, 100.0]);
    assert_shows(&h, [450.0, 300.0], [[200.0, 100.0], [700.0, 100.0], [800.0, 500.0], [100.0, 500.0]], "Perspective");
}

#[test]
fn a_skewed_box_keeps_its_middle_and_a_corner_slid_after_it_shows_the_mean() {
    let mut h = opened([100, 75, 200, 150], "edit.transform.skew");
    drag(&mut h, [200.0, 75.0], [240.0, 75.0]);
    assert_shows(&h, [220.0, 150.0], [[140.0, 75.0], [340.0, 75.0], [300.0, 225.0], [100.0, 225.0]], "Skew, the top edge");

    // The corner slides along its slanted side, as far as the drag goes that way.
    drag(&mut h, [340.0, 75.0], [340.0, 45.0]);
    assert_shows(&h, [221.87, 143.0], [[140.0, 75.0], [347.48, 46.99], [300.0, 225.0], [100.0, 225.0]], "Skew, a corner");
}
