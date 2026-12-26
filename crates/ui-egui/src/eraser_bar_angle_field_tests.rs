//! #25423: the Eraser's options bar has the brush Angle field between the Smoothing gear and Erase to
//! History. It edits the Eraser's own tip angle, as the Brush's field edits the Brush's.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::brush_angle_field_tests::{alerts, angle_field, bar, local, shown_angle, type_angle};
use crate::Tool;
use crate::paint_mouse::sync_tool_brush;

/// The alerts' whole words; the degree marks' spacing is set by the system's region.
const RANGE_ALERT: &str = "An integer between -180° and 180° is required. Closest value inserted.";
const INVALID_ALERT: &str = "Invalid numeric entry. An integer between -180° and 180° is required. Restored last valid value.";

/// Asserts `message` is the whole `expected` alert, ignoring only the spacing around the degree marks.
fn assert_alert(message: &str, expected: &str) {
    let squeeze = |s: &str| [" °", "\u{a0}°", "\u{202f}°"].iter().fold(s.to_owned(), |s, spaced| s.replace(spaced, "°"));
    assert_eq!(squeeze(message), squeeze(expected), "{message:?}");
}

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
    assert_alert(&shown[0], RANGE_ALERT);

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
fn a_fraction_keeps_its_whole_part_with_the_invalid_entry_alert() {
    let mut h = bar(Tool::Eraser);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 45.0}})).unwrap();
    h.run_steps(2);
    type_angle(&mut h, &local("12.5"));
    assert_eq!(h.state().session.tools.brush.angle, 12.0, "the whole part is kept, not rounded");
    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "one alert: {shown:?}");
    assert_alert(&shown[0], INVALID_ALERT);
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
        let text = angle_field(&h).accesskit_node().value();
        assert_eq!(text.as_deref().is_none_or(str::is_empty), !open, "{mode}: the field is empty only in Block mode: {text:?}");
    }
}

#[test]
fn switching_from_block_back_to_pencil_shows_the_kept_angle_again() {
    let mut h = bar(Tool::Eraser);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 60.0}})).unwrap();
    h.state_mut().ui.tool_options.eraser_mode = "block".into();
    h.run_steps(2);
    let blocked = angle_field(&h).accesskit_node().value();
    assert!(blocked.as_deref().is_none_or(str::is_empty), "the Block field is empty: {blocked:?}");
    assert!(angle_field(&h).accesskit_node().is_disabled(), "and closed");
    h.state_mut().ui.tool_options.eraser_mode = "pencil".into();
    h.run_steps(2);
    assert!(!angle_field(&h).accesskit_node().is_disabled(), "Pencil opens it again");
    assert_eq!(shown_angle(&h), Some(60.0), "with the retained angle");
    assert_eq!(h.state().session.tools.brush.angle, 60.0, "which was never changed");
}
