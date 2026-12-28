//! W, H, the angle and the skews of Free Transform's options bar after the box is distorted on the canvas: they come
//! from the box's longer sides (#28330). The numbers were measured in the reference application on a 500 x 300 layer.

use craft::behavior::kurbo::Point;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::active_view;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The options bar's W, H, angle, H skew and V skew fields.
const FIELDS: [&str; 5] = ["Width", "Height", "Angle", "Horizontal skew", "Vertical skew"];
const PLAIN: [f64; 5] = [100.0, 100.0, 0.0, 0.0, 0.0];

/// A 1000 x 700 document with a filled 500 x 300 layer at 200, 200 and the transform `command` open on it.
fn opened(command: &str) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1400.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 200, "width": 500, "height": 300})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.extras.snap = false;
        app
    });
    // The Properties panel has fields of the same names.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    invoke(&mut h, command);
    h
}

fn invoke(h: &mut AppHarness, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
}

/// Drags the box's part at `from` by `by`, both in document pixels, with `held` down.
fn drag(h: &mut AppHarness, held: Modifiers, from: [f64; 2], by: [f64; 2]) {
    let view = active_view(h.state()).unwrap();
    let [from, to] = [from, [from[0] + by[0], from[1] + by[1]]].map(|[x, y]| view.to_screen(Point::new(x, y)));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: held };
    h.event(Event::ModifiersChanged(held));
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for t in [0.5, 1.0] {
        h.event(Event::PointerMoved(from.lerp(to, t)));
        h.run_steps(1);
    }
    h.event(button(to, false));
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

fn ctrl_drag(h: &mut AppHarness, from: [f64; 2], by: [f64; 2]) {
    drag(h, Modifiers::COMMAND, from, by);
}

fn type_into(h: &mut AppHarness, label: &str, value: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(Event::Text(value.to_owned()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// The fields show `want`. A step of the canvas zoom rounds the pointer, so the last shown digit may differ by one.
#[track_caller]
fn assert_shows(h: &AppHarness, want: [f64; 5], what: &str) {
    let got = FIELDS.map(|label| {
        let value = h.get_by_label(label).value().unwrap_or_default();
        // The decimal mark and the minus sign are the system's.
        let number: String = value.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '−')).collect();
        number.replace('−', "-").replace(',', ".").parse::<f64>().unwrap_or_else(|_| panic!("{label} shows {value:?}"))
    });
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.021), "{what}: the bar shows {got:?}, not {want:?}");
}

#[test]
fn a_corner_pulled_inward_leaves_the_fields_and_one_pulled_outward_does_not() {
    for (corner, by) in [([200.0, 200.0], [100.0, 50.0]), ([700.0, 200.0], [-100.0, 50.0]), ([700.0, 500.0], [-100.0, -50.0]), ([200.0, 500.0], [100.0, -50.0])]
    {
        let mut h = opened("edit.freeTransform");
        ctrl_drag(&mut h, corner, by);
        let quad = h.state().ui.transform.as_ref().unwrap().quad_array();
        let to = [corner[0] + by[0], corner[1] + by[1]];
        assert!(quad.iter().any(|q| (q[0] - to[0]).abs() < 0.05 && (q[1] - to[1]).abs() < 0.05), "the corner went to {to:?}: {quad:?}");
        assert_shows(&h, PLAIN, &format!("the corner at {corner:?}"));
    }
    let mut h = opened("edit.freeTransform");
    ctrl_drag(&mut h, [700.0, 500.0], [100.0, 50.0]);
    assert_shows(&h, [120.42, 113.50, 4.76, 20.71, 0.0], "outward");
}

#[test]
fn an_upright_edge_dragged_along_itself_shows_v_skew() {
    let mut h = opened("edit.freeTransform");
    ctrl_drag(&mut h, [700.0, 350.0], [0.0, 50.0]);
    assert_shows(&h, [100.0, 100.0, 0.0, 0.0, 5.71], "the right edge");

    let mut h = opened("edit.freeTransform");
    ctrl_drag(&mut h, [700.0, 200.0], [0.0, -90.0]);
    assert_shows(&h, [100.0, 130.0, 0.0, 0.0, -10.20], "the top right corner");
}

#[test]
fn perspective_reads_the_longer_of_top_and_bottom() {
    let mut h = opened("edit.transform.perspective");
    drag(&mut h, Modifiers::NONE, [200.0, 200.0], [100.0, 0.0]);
    assert_shows(&h, [100.0, 100.0, 0.0, 18.43, 0.0], "the top left corner");
}

#[test]
fn a_box_turned_by_half_shows_negative_sizes_once_it_leans() {
    let mut h = opened("edit.freeTransform");
    type_into(&mut h, "Angle", "180");
    assert_shows(&h, [100.0, 100.0, 180.0, 0.0, 0.0], "typed");
    ctrl_drag(&mut h, [450.0, 500.0], [60.0, 0.0]);
    assert_shows(&h, [-100.0, -100.0, 0.0, 11.31, 0.0], "the bottom edge on the screen");
}

#[test]
fn a_flipped_box_shows_its_own_sides() {
    let mut h = opened("edit.freeTransform");
    invoke(&mut h, "edit.transform.flipHorizontal");
    assert_shows(&h, [-100.0, 100.0, 0.0, 0.0, 0.0], "flipped");
    ctrl_drag(&mut h, [700.0, 200.0], [100.0, -50.0]);
    assert_shows(&h, [120.42, -113.50, 175.24, -20.71, 0.0], "the right top corner on the screen");
}

#[test]
fn a_typed_v_skew_gives_way_to_what_the_corners_read() {
    let mut h = opened("edit.freeTransform");
    type_into(&mut h, "Vertical skew", "10");
    assert_shows(&h, [100.0, 100.0, 0.0, 0.0, 10.0], "typed");
    ctrl_drag(&mut h, [450.0, 200.0], [60.0, 0.0]);
    assert_shows(&h, [101.54, 101.95, 10.0, -1.31, 0.0], "the top edge");
}
