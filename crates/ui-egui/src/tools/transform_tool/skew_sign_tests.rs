//! #27201: the options bar's H skew is negative where the box's top edge leans to the right, after a drag in Skew mode and
//! typed into the field alike. The numbers are the reference application's readings.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::*;
use crate::canvas::document_display::active_view;

/// Edit > Transform > Skew over a 700 x 400 box at 100,100, run in the desktop app. In a window this high the task bar
/// hangs below the box, clear of its top edge.
fn skew_mode() -> Harness {
    let mut h = harness(app_with_square(900, photocraft_geom::Rect::new(100, 100, 800, 500)), egui::vec2(1900.0, 1200.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(rect_of(open(h.state())), [100.0, 100.0, 800.0, 500.0]);
    h
}

/// The options bar's field named `name`.
fn field<'a>(h: &'a Harness, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_label(name).find(|n| n.accesskit_node().role() != Role::Button).expect("the field")
}

/// The number the field named `name` shows.
fn shown(h: &Harness, name: &str) -> f64 {
    let text = field(h, name).value().expect("the field shows a value");
    let number: String = text.replace('\u{2212}', "-").chars().filter(|c| c.is_ascii_digit() || matches!(c, '-' | '.')).collect();
    number.parse().unwrap_or_else(|_| panic!("{name} shows {text:?}"))
}

#[test]
fn the_top_edge_dragged_to_the_right_shows_a_negative_h_skew() {
    let mut h = skew_mode();
    let view = active_view(h.state()).unwrap();
    let (from, to) = (view.to_screen(Point::new(450.0, 100.0)), view.to_screen(Point::new(550.0, 100.0)));
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=4 {
        h.hover_at(from + (to - from) * (i as f32 / 4.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
    let [a, b, c, d] = quad_of(open(h.state()));
    assert!((a[0] - 200.0).abs() < 1.0 && (b[0] - 900.0).abs() < 1.0, "the top edge follows the pointer: {a:?} {b:?}");
    assert!((c[0] - 800.0).abs() < 1e-6 && (d[0] - 100.0).abs() < 1e-6, "the bottom edge stays: {c:?} {d:?}");
    let skew = shown(&h, "Horizontal skew");
    assert!((skew + 14.04).abs() < 0.15, "a lean to the right is negative: {skew}");
    assert_eq!(shown(&h, "Vertical skew"), 0.0);
}

#[test]
fn a_typed_h_skew_leans_the_top_edge_to_the_left_and_reads_back() {
    let mut h = skew_mode();
    field(&h, "Horizontal skew").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    field(&h, "Horizontal skew").type_text("20");
    h.key_press(Key::Tab);
    h.run_steps(4);
    let [a, _, _, d] = quad_of(open(h.state()));
    assert!(a[0] < 100.0 && d[0] > 100.0, "the top moves left and the bottom right: {a:?} {d:?}");
    assert_eq!(shown(&h, "Horizontal skew"), 20.0, "the field reads back as typed");
}
