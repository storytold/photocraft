//! #25081: dragging a roundness handle of the picker's angle widget onto its centre gives roundness 0, as in the
//! reference application, and the brush then paints a flat line.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::rig::{canvas, drag};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The painted rows of column `x` of the active layer.
fn painted_rows(app: &PhotocraftApp, x: i32) -> usize {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..300).filter(|&y| surface.rgba(x, y)[3] > 0.05).count()
}

#[test]
fn a_handle_dragged_onto_the_centre_gives_roundness_zero_and_a_flat_stroke() {
    let mut h = canvas(Tool::Brush);
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 1, "angle": 0, "roundness": 1}})).unwrap();
    h.run_steps(3);
    let widget = h.get_by_label("Tip angle and roundness").rect();
    // At angle 0 the dots sit on the vertical axis, a major radius from the centre (85 % of the disc's).
    let top = widget.center() - vec2(0.0, widget.height() * 0.5 * 0.85);
    drag(&mut h, top, widget.center());
    let roundness = h.state().session.tools.brush.roundness;
    assert_eq!(roundness, 0.0, "the centre is roundness 0");

    let app = h.state_mut();
    app.run("paint.stroke", json!({"points": [[100, 150], [300, 150]]})).unwrap();
    let flat = painted_rows(app, 200);
    app.run("tools.setBrush", json!({"brush": {"roundness": 1}})).unwrap();
    app.run("paint.stroke", json!({"points": [[100, 150], [300, 150]]})).unwrap();
    let round = painted_rows(app, 250);
    assert!(flat > 0, "the flat tip paints");
    assert!(flat * 8 < round, "a 0 % tip paints a line much thinner than the round one: {flat} vs {round} rows");
}

#[test]
fn a_handle_dragged_part_way_keeps_todays_rule() {
    let mut h = canvas(Tool::Brush);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 0, "roundness": 1}})).unwrap();
    h.run_steps(3);
    let widget = h.get_by_label("Tip angle and roundness").rect();
    let radius = widget.height() * 0.5 * 0.85;
    drag(&mut h, widget.center() - vec2(0.0, radius), widget.center() - vec2(0.0, radius * 0.4));
    let roundness = h.state().session.tools.brush.roundness;
    assert!((roundness - 0.4).abs() < 0.08, "the distance along the axis over the radius: {roundness}");
}
