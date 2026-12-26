//! #17695: with the Eraser in Block mode, `[`, `]`, ⇧[ and ⇧] change nothing, as in Photoshop: the stored tip keeps
//! its size and hardness for Brush and Pencil mode, and no journal or history entry is added. In Brush and Pencil
//! mode the keys step the tip as before. Driven through real key input on the whole app.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::harness;
use crate::state::Tool;

/// The Eraser in `mode` with a 13 px, 100 % tip.
fn eraser(mode: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::Eraser);
    h.state_mut().run("tools.setBrush", json!({"size": 13.0, "hardness": 1.0})).unwrap();
    h.state_mut().ui.tool_options.eraser_mode = mode.into();
    h.run_steps(2);
    h
}

fn press(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(2);
}

/// The stored tip's size and hardness.
fn tip(h: &Harness<'static, Box<PhotocraftApp>>) -> (f32, f32) {
    let brush = &h.state().session.tools.brush;
    (brush.size, brush.hardness)
}

/// The journal length and the active document's undo steps.
fn recorded(h: &Harness<'static, Box<PhotocraftApp>>) -> (usize, usize) {
    let app = h.state();
    (app.session.journal.len(), app.session.active().map_or(0, |st| st.history.past_len()))
}

const KEYS: [(Modifiers, Key, &str); 4] = [
    (Modifiers::NONE, Key::CloseBracket, "]"),
    (Modifiers::NONE, Key::OpenBracket, "["),
    (Modifiers::SHIFT, Key::OpenBracket, "Shift+["),
    (Modifiers::SHIFT, Key::CloseBracket, "Shift+]"),
];

#[test]
fn block_mode_bracket_keys_leave_the_stored_tip_and_record_nothing() {
    let mut h = eraser("block");
    let (before_tip, before_recorded) = (tip(&h), recorded(&h));
    assert_eq!(before_tip, (13.0, 1.0));
    for (mods, key, name) in KEYS {
        press(&mut h, mods, key);
        assert_eq!(tip(&h), before_tip, "{name} in Block mode keeps the stored size and hardness");
        assert_eq!(recorded(&h), before_recorded, "{name} in Block mode adds no journal or history entry");
    }
    // Back in Brush mode the tip is the one Block mode left alone.
    h.state_mut().ui.tool_options.eraser_mode = "brush".into();
    h.run_steps(2);
    assert_eq!(tip(&h), (13.0, 1.0), "Brush mode finds the 13 px, 100 % tip");
    press(&mut h, Modifiers::NONE, Key::CloseBracket);
    assert!(tip(&h).0 > 13.0, "Brush mode: ] grows the tip");
}

#[test]
fn the_keys_still_step_the_tip_in_pencil_mode_and_for_other_tools() {
    let mut h = eraser("pencil");
    press(&mut h, Modifiers::NONE, Key::CloseBracket);
    assert!(tip(&h).0 > 13.0, "Pencil mode: ] grows the tip");
    press(&mut h, Modifiers::SHIFT, Key::OpenBracket);
    assert!(tip(&h).1 < 1.0, "Pencil mode: Shift+[ softens the tip");

    h.state_mut().ui.tool_options.eraser_mode = "block".into();
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(2);
    let before = tip(&h).0;
    press(&mut h, Modifiers::NONE, Key::CloseBracket);
    assert!(tip(&h).0 > before, "the Brush's ] still grows its tip with the Eraser left in Block mode");
}
