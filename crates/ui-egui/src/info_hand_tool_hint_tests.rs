//! The Info panel's line for the Hand tool, and the zoom lines while Ctrl or Alt is held (#28541).

use craft::imaging::ui::adjust::TonePicker;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;
use photocraft_engine::jobs::JobId;

use super::info_zoom_tool_hint_tests::{AppHarness, ZOOM_IN, harness, modifiers, move_pointer, shown};
use crate::canvas::testing::to_screen;
use crate::state::Tool;

const HAND: &str = if cfg!(target_os = "macos") {
    "Drag to scroll the image in any direction.  Option and Command give more options"
} else {
    "Drag to scroll the image in any direction.  Alt and Ctrl give more options"
};

#[test]
fn the_hand_hint_follows_the_keys_and_keeps_its_press_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::Hand);
    let start = to_screen(h.state(), [200.0, 150.0]);
    move_pointer(&mut h, start);
    assert!(shown(&h, HAND));

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    modifiers(&mut h, command);
    assert!(shown(&h, ZOOM_IN) && !shown(&h, HAND));
    modifiers(&mut h, Modifiers::ALT);
    assert!(shown(&h, "Zoom out") && !shown(&h, ZOOM_IN));
    modifiers(&mut h, Modifiers::NONE);
    assert!(shown(&h, HAND));

    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let end = start + egui::vec2(28.0, 18.0);
    move_pointer(&mut h, end);
    modifiers(&mut h, Modifiers::ALT);
    assert!(shown(&h, HAND) && !shown(&h, "Zoom out"), "the drag keeps the line of its press");
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT });
    h.run_steps(4);
    assert!(shown(&h, "Zoom out"), "the release shows the line for the keys held then");
}

fn press(h: &mut AppHarness, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerButton { pos, button, pressed, modifiers });
    h.run_steps(4);
}

/// A Hand harness with a filled layer, for a transform box.
fn layered() -> AppHarness {
    let mut h = harness();
    h.state_mut().run("layer.new.layer", serde_json::json!({})).unwrap();
    h.state_mut().run("edit.fill", serde_json::json!({"contents": "black"})).unwrap();
    crate::tool_memory::select(h.state_mut(), Tool::Hand);
    h.run_steps(4);
    h
}

fn open_box(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::transform_tool::begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(8);
}

#[test]
fn the_hand_hint_keeps_the_line_of_the_press_that_began_the_drag() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = layered();
    let start = to_screen(h.state(), [200.0, 150.0]);
    let end = start + egui::vec2(28.0, 18.0);

    // A box that closes before the release leaves its press without the Hand's line.
    open_box(&mut h);
    move_pointer(&mut h, start);
    press(&mut h, start, PointerButton::Primary, true, Modifiers::NONE);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    move_pointer(&mut h, end);
    assert!(!shown(&h, HAND));
    press(&mut h, end, PointerButton::Primary, false, Modifiers::NONE);
    move_pointer(&mut h, start);
    assert!(shown(&h, HAND));

    // A second button pressed during a drag does not start over.
    press(&mut h, start, PointerButton::Primary, true, Modifiers::NONE);
    move_pointer(&mut h, end);
    assert!(shown(&h, HAND));

    // Alt arrives in the frame of the second press, so the panel reads that frame.
    h.input_mut().events.push(Event::ModifiersChanged(Modifiers::ALT));
    h.input_mut().events.push(Event::PointerButton { pos: end, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::ALT });
    h.run_steps(4);
    assert!(shown(&h, HAND) && !shown(&h, "Zoom out"), "a second button does not start over");
    press(&mut h, end, PointerButton::Secondary, false, Modifiers::ALT);
    press(&mut h, end, PointerButton::Primary, false, Modifiers::ALT);
}

#[test]
fn the_hand_hint_shows_for_a_pointer_that_reaches_the_image_in_the_frame_of_its_press() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = layered();
    let off = to_screen(h.state(), [200.0, -40.0]);
    let on = to_screen(h.state(), [200.0, 150.0]);
    move_pointer(&mut h, off);
    assert!(crate::panels::info::hover_pixel(h.state()).is_none() && !shown(&h, HAND));

    // A touch brings the move and the press together, and takes the pointer away when it ends.
    h.input_mut().events.push(Event::PointerMoved(on));
    h.input_mut().events.push(Event::PointerButton { pos: on, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert!(crate::panels::info::hover_pixel(h.state()).is_some());
    assert!(shown(&h, HAND), "the drag shows the line of a press on the image");
    let end = on + egui::vec2(28.0, 18.0);
    move_pointer(&mut h, end);
    assert!(shown(&h, HAND));
    press(&mut h, end, PointerButton::Primary, false, Modifiers::NONE);

    // A press off the image, brought by the pointer in the same frame, has no line.
    h.input_mut().events.push(Event::PointerMoved(off));
    h.input_mut().events.push(Event::PointerButton { pos: off, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert!(!shown(&h, HAND), "a press off the image keeps no line");
}

#[test]
fn a_floating_panel_keeps_the_hand_hint_when_the_pointer_leaves_right_after_the_press() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    crate::tool_memory::select(h.state_mut(), Tool::Hand);
    let float = serde_json::json!({"panel": "info", "x": 60, "y": 90, "width": 300, "height": 400});
    h.state_mut().run("window.panel.float", float).unwrap();
    h.run_steps(8);
    let on = to_screen(h.state(), [200.0, 150.0]);
    move_pointer(&mut h, on);
    assert!(shown(&h, HAND));
    // The drag scrolls the image with the pointer, so an image point stays under it: the pointer leaves the canvas for
    // the floating panel, a layer above it, where the canvas has no place for the Info panel.
    let off = h.get_by_role_and_label(Role::Label, HAND).rect().center();

    h.event(Event::PointerButton { pos: on, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    move_pointer(&mut h, off);
    assert!(crate::panels::info::hover_pixel(h.state()).is_none());
    assert!(shown(&h, HAND), "the drag keeps the line of its press on the image");
}

#[test]
fn the_hand_hint_returns_at_the_release_of_a_drag_that_began_off_the_canvas() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = layered();
    let on = to_screen(h.state(), [200.0, 150.0]);
    let beside = egui::pos2(crate::canvas::testing::view(h.state()).expect("the canvas shows a view").rect.left() - 10.0, on.y);
    move_pointer(&mut h, beside);
    press(&mut h, beside, PointerButton::Primary, true, Modifiers::NONE);
    move_pointer(&mut h, on);
    assert!(crate::panels::info::hover_pixel(h.state()).is_some() && !shown(&h, HAND), "the press began off the image and keeps no line");
    // The release moves nothing the panel reads but the button.
    press(&mut h, on, PointerButton::Primary, false, Modifiers::NONE);
    assert!(shown(&h, HAND), "the release shows the line of the pointer's place");
}

#[test]
fn the_hand_hint_is_empty_while_the_canvas_turns_the_hand_off() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = layered();
    let at = to_screen(h.state(), [30.0, 150.0]);
    move_pointer(&mut h, at);
    assert!(shown(&h, HAND));

    // The HUD Color Picker of the Shift+Alt right press.
    let hud = Modifiers::SHIFT | Modifiers::ALT;
    modifiers(&mut h, hud);
    assert!(shown(&h, "Zoom out"));
    press(&mut h, at, PointerButton::Secondary, true, hud);
    assert!(!shown(&h, "Zoom out") && !shown(&h, HAND), "the HUD press zooms nothing");
    press(&mut h, at, PointerButton::Secondary, false, hud);
    modifiers(&mut h, Modifiers::NONE);

    // An eyedropper armed on the image takes its drag. Arming runs no command.
    h.state_mut().run("layer.newAdjustmentLayer.levels", serde_json::json!({})).unwrap();
    h.run_steps(8);
    move_pointer(&mut h, at);
    assert!(shown(&h, HAND));
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    crate::layer_picker::arm(h.state_mut(), layer, Some(TonePicker::White));
    h.run_steps(4);
    assert!(crate::dialogs::canvas_input::armed(h.state()).is_some() && crate::panels::info::hover_pixel(h.state()).is_some());
    assert!(!shown(&h, HAND));
    modifiers(&mut h, Modifiers::ALT);
    assert!(!shown(&h, "Zoom out"));
    modifiers(&mut h, Modifiers::NONE);
    crate::layer_picker::arm(h.state_mut(), layer, None);
    h.run_steps(4);
    assert!(shown(&h, HAND));

    // A transform that commits in the background holds the canvas.
    open_box(&mut h);
    h.state_mut().transform_preview.as_mut().unwrap().committing = Some(JobId(u64::MAX));
    h.run_steps(4);
    move_pointer(&mut h, at);
    assert!(crate::panels::info::hover_pixel(h.state()).is_some() && !shown(&h, HAND));
    modifiers(&mut h, Modifiers::ALT);
    assert!(!shown(&h, "Zoom out"));
}
