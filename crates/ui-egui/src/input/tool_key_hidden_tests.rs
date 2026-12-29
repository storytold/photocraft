//! #12594: tool letters while Disable Shortcuts for Hidden Toolbar Extras is on, measured in the reference application.

use super::{Key, Modifiers, PhotocraftApp, Tool};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use egui_kittest::Harness;
use serde_json::json;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()))
}

/// Moves `tools` to Extra Tools, with the checkbox `off`.
fn hide(h: &mut H, tools: &[&str], off: bool) {
    h.state_mut().run("edit.toolbar", json!({"reset": true, "extras": [tools], "disableHiddenShortcuts": off})).unwrap();
    h.run_steps(2);
}

fn use_tool(h: &mut H, tool: Tool) {
    let ctx = h.ctx.clone();
    crate::tool_memory::select(h.state_mut(), tool);
    ctx.request_repaint();
    h.run_steps(2);
}

fn after(h: &mut H, key: Key, mods: Modifiers) -> Tool {
    tap(h, key, mods);
    h.state().ui.tool
}

#[test]
fn a_letter_whose_last_used_tool_is_hidden_does_nothing() {
    for shift_switch in [true, false] {
        let mut h = harness();
        h.state_mut().session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        // An older visible tool of the group is no fallback either.
        use_tool(&mut h, Tool::Lasso);
        use_tool(&mut h, Tool::MagneticLasso);
        hide(&mut h, &["MagneticLasso"], true);
        assert_eq!(after(&mut h, Key::V, Modifiers::NONE), Tool::Move);
        assert_eq!(after(&mut h, Key::L, Modifiers::NONE), Tool::Move, "Shift switch: {shift_switch}");
        assert!(h.state().ui.spring.is_none(), "nothing is held");
        // Off, the hidden tool keeps its letter.
        hide(&mut h, &["MagneticLasso"], false);
        assert_eq!(after(&mut h, Key::L, Modifiers::NONE), Tool::MagneticLasso, "Shift switch: {shift_switch}");
    }
}

/// Without the "…" slot the dialog shows the checkbox held on, so the keys are off whatever is stored.
#[test]
fn without_the_extras_slot_hidden_tools_answer_no_key() {
    let mut h = harness();
    hide(&mut h, &["Frame"], false);
    for (more, k) in [(true, Tool::Frame), (false, Tool::Move)] {
        h.state_mut().run("edit.toolbar", json!({"showMore": more})).unwrap();
        use_tool(&mut h, Tool::Move);
        assert_eq!(after(&mut h, Key::K, Modifiers::NONE), k, "extras slot shown: {more}");
    }
}

#[test]
fn shift_letter_cycles_only_the_visible_tools() {
    let mut h = harness();
    use_tool(&mut h, Tool::MagneticLasso);
    use_tool(&mut h, Tool::PolygonLasso);
    hide(&mut h, &["PolygonLasso"], true);
    // From the hidden tool the step wraps to the first visible one.
    for expected in [Tool::SelectionBrush, Tool::Lasso, Tool::MagneticLasso, Tool::SelectionBrush] {
        assert_eq!(after(&mut h, Key::L, Modifiers::SHIFT), expected);
    }
}

#[test]
fn from_a_hidden_tool_the_plain_letter_returns_to_the_last_visible_one() {
    let mut h = harness();
    hide(&mut h, &["PolygonLasso"], true);
    use_tool(&mut h, Tool::MagneticLasso);
    use_tool(&mut h, Tool::PolygonLasso);
    assert_eq!(after(&mut h, Key::L, Modifiers::NONE), Tool::MagneticLasso);
}

#[test]
fn with_nothing_remembered_the_letter_picks_the_first_visible_tool() {
    let mut h = harness();
    hide(&mut h, &["SelectionBrush"], true);
    h.state_mut().ui.group_tools.clear();
    assert_eq!(after(&mut h, Key::L, Modifiers::NONE), Tool::Lasso);
}

#[test]
fn a_letter_with_every_tool_hidden_and_a_hidden_tools_own_key_do_nothing() {
    let mut h = harness();
    h.state_mut().run("prefs.set", json!({"path": "shortcuts.tools.select.brush", "value": "F6"})).unwrap();
    for (off, k, f6) in [(true, Tool::Move, Tool::Move), (false, Tool::Frame, Tool::Brush)] {
        hide(&mut h, &["Frame", "Brush"], off);
        use_tool(&mut h, Tool::Move);
        assert_eq!(after(&mut h, Key::K, Modifiers::SHIFT), k, "Shift+K, off: {off}");
        use_tool(&mut h, Tool::Move);
        assert_eq!(after(&mut h, Key::K, Modifiers::NONE), k, "K, off: {off}");
        use_tool(&mut h, Tool::Move);
        assert_eq!(after(&mut h, Key::F6, Modifiers::NONE), f6, "F6, off: {off}");
    }
}

fn further(h: &mut H, tool: Tool, keys: &[&str]) {
    h.state_mut().run("edit.keyboardShortcuts", json!({"alternates": {crate::tool_shortcuts::id(tool): keys}, "checkMenuKeys": false})).unwrap();
    h.run_steps(2);
}

/// K is Frame's main key and Move's further key: with Frame hidden, K still selects Move (#21295).
#[test]
fn a_visible_tool_keeps_the_further_letter_it_shares_with_a_hidden_tool() {
    let mut h = harness();
    further(&mut h, Tool::Move, &["K"]);
    hide(&mut h, &["Frame"], true);
    use_tool(&mut h, Tool::Brush);
    h.state_mut().ui.group_tools.clear();
    assert_eq!(after(&mut h, Key::K, Modifiers::NONE), Tool::Move);
}

/// X only Brush has, and F10 is no letter while Brush shares B: both are bound apart from Brush's own command (#21295).
#[test]
fn a_hidden_tools_further_keys_do_nothing() {
    let mut h = harness();
    further(&mut h, Tool::Brush, &["X", "F10"]);
    for (off, want) in [(false, Tool::Brush), (true, Tool::Move)] {
        hide(&mut h, &["Brush"], off);
        for key in [Key::X, Key::F10] {
            use_tool(&mut h, Tool::Move);
            assert_eq!(after(&mut h, key, Modifiers::NONE), want, "{key:?}, off: {off}");
        }
    }
}
