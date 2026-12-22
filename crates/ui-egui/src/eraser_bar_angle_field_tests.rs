//! #25423: the Eraser's options bar has the brush Angle field between the Smoothing gear and Erase to
//! History. It edits the Eraser's own tip angle, as the Brush's field edits the Brush's.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::brush_angle_field_tests::{alerts, angle_field, bar, shown_angle, type_angle};
use crate::Tool;
use crate::paint_mouse::sync_tool_brush;

#[test]
fn the_angle_sits_between_the_smoothing_gear_and_erase_to_history() {
    let h = bar(Tool::Eraser);
    let gear = h.get_by_role_and_label(Role::Button, "Smoothing options").rect();
    let field = angle_field(&h).rect();
    let history = h.get_by_role_and_label(Role::CheckBox, "Erase to History").rect();
    assert!(gear.right() <= field.left(), "the Smoothing gear, then the Angle");
    assert!(field.right() <= history.left(), "the Angle, then Erase to History");
}

#[test]
fn the_field_edits_the_erasers_angle_and_the_brush_keeps_its_own() {
    let mut h = bar(Tool::Brush);
    sync_tool_brush(h.state_mut());
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 60.0}})).unwrap();

    h.state_mut().ui.tool = Tool::Eraser;
    sync_tool_brush(h.state_mut());
    h.run_steps(2);
    type_angle(&mut h, "25");
    assert_eq!(h.state().session.tools.brush.angle, 25.0, "the field sets the Eraser's tip angle");
    type_angle(&mut h, "400");
    assert_eq!(h.state().session.tools.brush.angle, 180.0, "past the range keeps the closest end");
    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "and says so once: {shown:?}");
    assert!(shown[0].starts_with("An integer between"), "with the range alert, not the invalid-entry one: {shown:?}");

    h.state_mut().ui.tool = Tool::Brush;
    sync_tool_brush(h.state_mut());
    h.run_steps(2);
    assert_eq!(h.state().session.tools.brush.angle, 60.0, "the Brush keeps its angle");
    h.state_mut().ui.tool = Tool::Eraser;
    sync_tool_brush(h.state_mut());
    h.run_steps(2);
    assert_eq!(shown_angle(&h), Some(180.0), "the Eraser's field shows the Eraser's angle again");
}

#[test]
fn the_pencil_eraser_keeps_the_field_open_and_the_block_eraser_closes_it() {
    for (mode, open) in [("pencil", true), ("block", false)] {
        let mut h = bar(Tool::Eraser);
        h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 60.0}})).unwrap();
        h.state_mut().ui.tool_options.eraser_mode = mode.into();
        h.run_steps(2);
        assert_eq!(!angle_field(&h).accesskit_node().is_disabled(), open, "{mode}");
        assert_eq!(shown_angle(&h), open.then_some(60.0), "{mode}");
        assert_eq!(h.state().session.tools.brush.angle, 60.0, "{mode}: the stored angle stays");
    }
}
