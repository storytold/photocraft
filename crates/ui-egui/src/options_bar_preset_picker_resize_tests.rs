//! #19786: the tool preset picker under the options bar's tool icon grows by the grip in its bottom right corner alone;
//! its right and bottom edges do not resize it. Its top left stays under the icon, it never gets smaller than its
//! default size nor leaves the window, the list grows with it, and the size is one size for every tool, kept when the
//! picker closes and reopens and reported by `ui.inspect`.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

#[path = "options_bar_preset_picker_grip_mark_tests.rs"]
mod options_bar_preset_picker_grip_mark_tests;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";

/// The app with a new document and `tool` chosen.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool (the toolbar's button for it is lower).
fn tool_icon(h: &H, tool: Tool) -> Rect {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon")
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

/// The area of the layer the picker is shown on.
fn layer(h: &H) -> Rect {
    let popover = picker(h).expect("the picker is open");
    h.ctx.layer_id_at(popover.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the picker's layer")
}

/// Checks that the picker's dialog fills its layer and that the layer lies inside the window.
fn assert_fills_its_layer_in_the_window(h: &H) {
    let (popover, area, window) = (picker(h).expect("the picker is open"), layer(h), h.ctx.content_rect());
    assert!(
        (popover.min - area.min).length() <= 1.0 && (popover.max - area.max).length() <= 1.0,
        "the dialog fills its layer: dialog {popover:?}, layer {area:?}"
    );
    assert!(window.contains_rect(area), "the layer lies inside the window: {area:?} in {window:?}");
}

/// The picker's Current Tool Only check box.
fn check_box(h: &H) -> Rect {
    let popover = picker(h).expect("the picker is open");
    let label = crate::i18n::tr(crate::i18n::current(), "Current Tool Only");
    h.query_all_by_role_and_label(Role::CheckBox, label).map(|n| n.rect()).find(|r| popover.contains_rect(*r)).expect("the picker's check box")
}

/// The picker's list of presets.
fn list(h: &H) -> Rect {
    let popover = picker(h).expect("the picker is open");
    let label = crate::i18n::tr(crate::i18n::current(), "Tool Presets");
    h.query_all_by_label(label)
        .map(|n| n.rect())
        .filter(|r| popover.contains_rect(*r))
        .max_by(|a, b| a.height().total_cmp(&b.height()))
        .expect("the picker's list")
}

fn press(h: &mut H, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    press(h, at, true);
    press(h, at, false);
    h.run_steps(3);
}

/// A drag of the primary button from `from` by `by`, in steps.
fn drag(h: &mut H, from: Pos2, by: Vec2) {
    h.hover_at(from);
    h.run_steps(2);
    press(h, from, true);
    for i in 1..=8 {
        h.event(egui::Event::PointerMoved(from + by * (i as f32 / 8.0)));
        h.run_steps(1);
    }
    press(h, from + by, false);
    h.run_steps(3);
}

/// The app with `tool` chosen and the picker open.
fn opened(tool: Tool) -> H {
    let mut h = harness(tool);
    let icon = tool_icon(&h, tool);
    click(&mut h, icon.center());
    assert!(picker(&h).is_some(), "a click on the tool icon opens the picker");
    h
}

/// A point just inside the picker's bottom right corner, on its grip.
fn grip(popover: Rect) -> Pos2 {
    popover.right_bottom() - vec2(2.0, 2.0)
}

#[test]
fn the_corner_grip_grows_the_picker_to_the_bottom_right_and_its_list_with_it() {
    // Current Tool Only off lists every tool's presets, more than the default size shows.
    let mut h = opened(Tool::Gradient);
    let check = check_box(&h).center();
    click(&mut h, check);
    let before = picker(&h).expect("the picker stays open");
    let list_before = list(&h);
    let check_before = check_box(&h);

    drag(&mut h, grip(before), vec2(120.0, 120.0));
    let after = picker(&h).expect("the picker stays open after the drag");
    assert!(after.width() > before.width() + 60.0 && after.height() > before.height() + 60.0, "the grip grows it: {before:?} -> {after:?}");
    assert!(
        (after.left() - before.left()).abs() <= 1.0 && (after.top() - before.top()).abs() <= 1.0,
        "the top left stays under the icon: {before:?} -> {after:?}"
    );
    let list_after = list(&h);
    assert!(
        list_after.height() > list_before.height() + 60.0 && list_after.width() > list_before.width() + 60.0,
        "the list grows with the picker: {list_before:?} -> {list_after:?} (picker {before:?} -> {after:?})"
    );
    let check_after = check_box(&h);
    assert!(check_after.top() > check_before.top() + 60.0, "Current Tool Only stays at the bottom: {check_before:?} -> {check_after:?}");
    assert!(check_after.left() - after.left() < after.width() / 4.0, "Current Tool Only stays at the left: {check_after:?} in {after:?}");
    for button in ["Tool Preset Options", "Create new tool preset"] {
        let at = h.query_all_by_label(button).map(|n| n.rect()).find(|r| after.contains_rect(*r)).expect("the button inside the picker");
        assert!(at.left() >= list_after.right() - 1.0, "{button} stays right of the list: {at:?} vs {list_after:?}");
        assert!(after.right() - at.right() < after.width() / 4.0, "{button} stays at the right: {at:?} in {after:?}");
        assert!(at.bottom() < list_after.center().y, "{button} stays at the top: {at:?} vs {list_after:?}");
    }

    // The top left corner has no grip: a drag on it neither moves nor resizes the picker.
    drag(&mut h, after.left_top() + vec2(2.0, 2.0), vec2(-40.0, -40.0));
    assert_eq!(picker(&h), Some(after), "the top left corner does not resize the picker");
}

#[test]
fn the_first_time_it_opens_the_picker_fills_its_default_size_under_the_icon() {
    let mut h = harness(Tool::Gradient);
    let icon = tool_icon(&h, Tool::Gradient);
    click(&mut h, icon.center());
    assert_fills_its_layer_in_the_window(&h);
    let area = layer(&h);
    assert!((area.left() - icon.left()).abs() <= 1.0, "its left edge is under the icon's: {icon:?} -> {area:?}");
    // Every tool's presets are more than fit: they scroll, and the list and the picker keep their size.
    let list_before = list(&h);
    let check = check_box(&h).center();
    click(&mut h, check);
    let (list_after, area_after) = (list(&h), layer(&h));
    assert!((list_after.height() - list_before.height()).abs() <= 1.0, "more presets make the list no taller: {list_before:?} -> {list_after:?}");
    assert!((area_after.size() - area.size()).length() <= 1.0, "more presets make the picker no larger: {area:?} -> {area_after:?}");
}

#[test]
fn the_right_and_bottom_edges_do_not_resize_the_picker() {
    let mut h = opened(Tool::Gradient);
    let before = picker(&h).expect("the picker is open");
    // Just inside each edge, away from the corner.
    drag(&mut h, before.right_center() - vec2(2.0, 0.0), vec2(80.0, 0.0));
    let after_right = picker(&h).expect("the picker stays open after the drag");
    assert!((after_right.width() - before.width()).abs() <= 1.0, "the right edge does not resize it: {before:?} -> {after_right:?}");
    drag(&mut h, after_right.center_bottom() - vec2(0.0, 2.0), vec2(0.0, 80.0));
    let after_bottom = picker(&h).expect("the picker stays open after the drag");
    assert!((after_bottom.height() - before.height()).abs() <= 1.0, "the bottom edge does not resize it: {before:?} -> {after_bottom:?}");
    drag(&mut h, grip(after_bottom), vec2(80.0, 0.0));
    let by_corner = picker(&h).expect("the picker stays open after the drag");
    assert!(by_corner.width() > before.width() + 40.0, "the corner grip still resizes it: {before:?} -> {by_corner:?}");
    assert!((by_corner.height() - before.height()).abs() <= 1.0, "a sideways drag of the corner changes only the width: {before:?} -> {by_corner:?}");
}

#[test]
fn the_picker_never_gets_smaller_than_its_default_size() {
    // The reference application's measured default size, the least the picker resizes to.
    let least = vec2(267.0, 169.0);
    let mut h = opened(Tool::Gradient);
    let opened_at = picker(&h).unwrap();
    drag(&mut h, grip(opened_at), vec2(-150.0, -100.0));
    let after = picker(&h).expect("the picker stays open after the drag");
    assert!(after.width() >= least.x - 1.0 && after.height() >= least.y - 1.0, "no smaller than its default: {opened_at:?} -> {after:?}");
    drag(&mut h, grip(after), vec2(-60.0, -60.0));
    let again = picker(&h).expect("the picker stays open after the drag");
    assert!(
        (again.width() - after.width()).abs() <= 1.0 && (again.height() - after.height()).abs() <= 1.0,
        "a drag past the least size stops there: {after:?} -> {again:?}"
    );
}

#[test]
fn the_size_is_kept_on_reopen_and_for_every_tool_and_ui_inspect_reports_it() {
    let mut h = opened(Tool::Crop);
    let default = picker(&h).unwrap();
    drag(&mut h, grip(default), vec2(100.0, 80.0));
    let resized = picker(&h).unwrap();
    assert!(resized.width() > default.width() + 50.0, "the grip grew it: {default:?} -> {resized:?}");
    let inspected = crate::panels::preset_panels::tool_presets::inspect_picker(h.state())["size"].clone();
    let width = inspected["width"].as_f64().unwrap_or_default() as f32;
    assert!((width - resized.width()).abs() <= 1.0, "ui.inspect reports the picker's size: {inspected} vs {resized:?}");

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(picker(&h).is_none(), "Escape closes it");
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(2);
    let icon = tool_icon(&h, Tool::Brush);
    click(&mut h, icon.center());
    let reopened = picker(&h).expect("the Brush's picker opens");
    assert!(
        (reopened.width() - resized.width()).abs() <= 1.0 && (reopened.height() - resized.height()).abs() <= 1.0,
        "another tool's picker opens at the size it was left at: {resized:?} vs {reopened:?}"
    );
}

#[test]
fn a_drag_past_the_window_edge_stops_the_picker_there_with_its_top_left_under_the_icon() {
    let mut h = opened(Tool::Gradient);
    let before = picker(&h).unwrap();
    let screen = h.ctx.content_rect();
    // Far past the window's right and bottom edges: wider and taller than the room right of and below the icon.
    drag(&mut h, grip(before), screen.size() * 2.0);
    let after = picker(&h).expect("the picker stays open after the drag");
    assert!(after.width() > before.width() && after.height() > before.height(), "the grip grew it: {before:?} -> {after:?}");
    assert!(
        (after.left() - before.left()).abs() <= 1.0 && (after.top() - before.top()).abs() <= 1.0,
        "the top left stays under the icon: {before:?} -> {after:?}"
    );
    assert!(screen.contains_rect(after), "the picker stays inside the window: {after:?} in {screen:?}");
}

#[test]
fn a_size_kept_in_a_larger_window_reopens_in_the_room_under_the_icon_after_the_window_shrinks() {
    let mut h = opened(Tool::Gradient);
    let before = picker(&h).unwrap();
    let screen = h.ctx.content_rect();
    drag(&mut h, grip(before), screen.size() * 2.0);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(picker(&h).is_none(), "Escape closes it");
    h.set_size(vec2(500.0, 400.0));
    h.run_steps(4);
    let icon = tool_icon(&h, Tool::Gradient);
    click(&mut h, icon.center());
    let reopened = picker(&h).expect("the picker opens again");
    assert!(
        (reopened.left() - icon.left()).abs() <= 1.0 && (reopened.top() - icon.bottom()).abs() <= 1.0,
        "the top left stays under the icon: {icon:?} -> {reopened:?}"
    );
    assert!(h.ctx.content_rect().contains_rect(reopened), "the picker stays inside the smaller window: {reopened:?}");
}

#[test]
fn in_a_right_to_left_language_the_picker_hangs_from_the_icons_right_edge_and_the_left_grip_resizes_it() {
    if !crate::i18n::needs_catalogs() {
        return;
    }
    let mut h = harness(Tool::Gradient);
    h.state_mut().run("prefs.set", json!({"path": "interface.language", "value": "he"})).expect("choose Hebrew");
    h.run_steps(4);
    assert!(crate::direction::is_rtl(), "Hebrew draws right-to-left");
    let label = crate::i18n::tr(crate::i18n::current(), Tool::Gradient.label());
    let icon = h.query_all_by_label(label).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon");
    click(&mut h, icon.center());
    assert!(picker(&h).is_some(), "a click on the tool icon opens the picker");
    let before = picker(&h).expect("the picker is open");
    // The picker's width is what the strip between the icon and the window's right edge would leave (about 80 points)
    // if its bounds began at the icon's left edge.
    assert!(before.width() > 120.0, "the picker is not squeezed beside the icon: {before:?}");
    assert!((before.right() - icon.right()).abs() <= 1.0, "its right edge is under the icon's: {icon:?} -> {before:?}");
    assert_fills_its_layer_in_the_window(&h);
    let area = layer(&h);
    assert!((area.right() - icon.right()).abs() <= 1.0, "its layer ends at the icon's right edge: {icon:?} -> {area:?}");
    // The resizing corner is the bottom left one, and the mark is there.
    options_bar_preset_picker_grip_mark_tests::assert_a_mark_in(
        &h,
        before,
        options_bar_preset_picker_grip_mark_tests::bottom_left(before),
        before.left_bottom() + vec2(2.0, -2.0),
    );
    drag(&mut h, before.left_bottom() + vec2(2.0, -2.0), vec2(-100.0, 80.0));
    let after = picker(&h).expect("the picker stays open after the drag");
    assert!(after.width() > before.width() + 50.0 && after.height() > before.height() + 40.0, "the left grip grows it: {before:?} -> {after:?}");
    assert!(
        (after.right() - before.right()).abs() <= 1.0 && (after.top() - before.top()).abs() <= 1.0,
        "its top right stays under the icon: {before:?} -> {after:?}"
    );
    assert_fills_its_layer_in_the_window(&h);

    // The size the user left it at is used the next time, hung from the icon's right edge again.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(picker(&h).is_none(), "Escape closes it");
    click(&mut h, icon.center());
    let reopened = picker(&h).expect("the picker opens again");
    assert!((reopened.min - after.min).length() <= 1.0 && (reopened.max - after.max).length() <= 1.0, "it reopens as it was left: {after:?} -> {reopened:?}");
}
