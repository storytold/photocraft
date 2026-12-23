//! #27608: with Show Overlay off, holding Alt+Shift with the Clone Stamp shows the Clone Source
//! overlay for as long as both keys are held. Driven through real egui input on the real canvas.

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const OVERLAY: &str = "Clone source overlay";
const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

fn held(h: &mut Harness<'static, Box<PhotocraftApp>>, m: Modifiers) -> bool {
    h.event(egui::Event::ModifiersChanged(m));
    h.run_steps(2);
    h.query_by_label(OVERLAY).is_some()
}

/// The harness with a clone source set, Show Overlay off and the pointer resting on the canvas.
fn overlay_off(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(tool);
    h.state_mut().run("cloneSource.set", json!({"source": [100, 100]})).unwrap();
    h.state_mut().session.presets_mut().clone.overlay.show = false;
    hover(&mut h, 150.0, 150.0, Modifiers::NONE);
    h
}

#[test]
fn alt_shift_shows_the_overlay_only_while_both_keys_are_held() {
    let mut h = overlay_off(Tool::CloneStamp);
    let revision = h.state().session.active().unwrap().revision;
    assert!(!held(&mut h, Modifiers::NONE), "no keys");
    assert!(held(&mut h, ALT_SHIFT), "Alt+Shift");
    assert!(!held(&mut h, Modifiers::ALT), "Shift released, Alt alone");
    assert!(held(&mut h, ALT_SHIFT), "again");
    assert!(!held(&mut h, Modifiers::SHIFT), "Alt released");
    assert!(!held(&mut h, ALT_SHIFT | Modifiers::CTRL), "with Ctrl");
    assert!(!held(&mut h, ALT_SHIFT | Modifiers::COMMAND), "with Command");
    assert!(held(&mut h, ALT_SHIFT), "Command released");
    assert!(!h.state().session.presets().clone.overlay.show, "the setting is untouched");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "no edit");
}

#[test]
fn alt_shift_keeps_the_overlay_hidden_during_a_stroke() {
    let mut h = overlay_off(Tool::CloneStamp);
    let from = crate::guide_cursor_tests::screen(&h, 150.0, 150.0);
    let to = crate::guide_cursor_tests::screen(&h, 170.0, 150.0);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "a stroke is in progress");
    assert!(!held(&mut h, ALT_SHIFT), "stroke in progress");
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_none(), "the stroke ended");
    assert!(held(&mut h, ALT_SHIFT), "between strokes again");
}

#[test]
fn alt_shift_keeps_the_overlay_hidden_in_the_other_cases() {
    let mut h = overlay_off(Tool::Healing);
    assert!(!held(&mut h, ALT_SHIFT), "Healing Brush");

    let mut h = overlay_off(Tool::CloneStamp);
    h.state_mut().session.presets_mut().clone.overlay.show = true;
    assert!(held(&mut h, Modifiers::NONE), "Show Overlay on");
    assert!(!held(&mut h, ALT_SHIFT), "Show Overlay on hides under Alt, as before");

    let mut h = harness(Tool::CloneStamp);
    h.state_mut().session.presets_mut().clone.overlay.show = false;
    hover(&mut h, 150.0, 150.0, Modifiers::NONE);
    assert!(!held(&mut h, ALT_SHIFT), "no source");
}
