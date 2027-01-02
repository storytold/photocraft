//! #12594: tool letters while Disable Shortcuts for Hidden Toolbar Extras is on, measured in the reference application.

use super::{Key, Modifiers, PhotocraftApp, Tool};
use crate::canvas::testing;
use serde_json::json;

fn new_app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

/// Moves `tools` to Extra Tools, with the checkbox `off`.
fn hide(app: &mut PhotocraftApp, tools: &[&str], off: bool) {
    app.run("edit.toolbar", json!({"reset": true, "extras": [tools], "disableHiddenShortcuts": off})).unwrap();
    testing::frame(app);
}

fn use_tool(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    testing::frame(app);
}

fn after(app: &mut PhotocraftApp, key: Key, mods: Modifiers) -> Tool {
    testing::key(app, key, mods);
    app.ui.tool
}

#[test]
fn a_letter_whose_last_used_tool_is_hidden_does_nothing() {
    for shift_switch in [true, false] {
        let mut app = new_app();
        app.session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        // An older visible tool of the group is no fallback either.
        use_tool(&mut app, Tool::Lasso);
        use_tool(&mut app, Tool::MagneticLasso);
        hide(&mut app, &["MagneticLasso"], true);
        assert_eq!(after(&mut app, Key::V, Modifiers::NONE), Tool::Move);
        assert_eq!(after(&mut app, Key::L, Modifiers::NONE), Tool::Move, "Shift switch: {shift_switch}");
        assert!(app.ui.spring.is_none(), "nothing is held");
        // Off, the hidden tool keeps its letter.
        hide(&mut app, &["MagneticLasso"], false);
        assert_eq!(after(&mut app, Key::L, Modifiers::NONE), Tool::MagneticLasso, "Shift switch: {shift_switch}");
    }
}

/// Without the "…" slot the dialog shows the checkbox held on, so the keys are off whatever is stored.
#[test]
fn without_the_extras_slot_hidden_tools_answer_no_key() {
    let mut app = new_app();
    hide(&mut app, &["Frame"], false);
    for (more, k) in [(true, Tool::Frame), (false, Tool::Move)] {
        app.run("edit.toolbar", json!({"showMore": more})).unwrap();
        use_tool(&mut app, Tool::Move);
        assert_eq!(after(&mut app, Key::K, Modifiers::NONE), k, "extras slot shown: {more}");
    }
}

#[test]
fn shift_letter_cycles_only_the_visible_tools() {
    let mut app = new_app();
    use_tool(&mut app, Tool::MagneticLasso);
    use_tool(&mut app, Tool::PolygonLasso);
    hide(&mut app, &["PolygonLasso"], true);
    // From the hidden tool the step wraps to the first visible one.
    for expected in [Tool::SelectionBrush, Tool::Lasso, Tool::MagneticLasso, Tool::SelectionBrush] {
        assert_eq!(after(&mut app, Key::L, Modifiers::SHIFT), expected);
    }
}

#[test]
fn from_a_hidden_tool_the_plain_letter_returns_to_the_last_visible_one() {
    let mut app = new_app();
    hide(&mut app, &["PolygonLasso"], true);
    use_tool(&mut app, Tool::MagneticLasso);
    use_tool(&mut app, Tool::PolygonLasso);
    assert_eq!(after(&mut app, Key::L, Modifiers::NONE), Tool::MagneticLasso);
}

#[test]
fn with_nothing_remembered_the_letter_picks_the_first_visible_tool() {
    let mut app = new_app();
    hide(&mut app, &["SelectionBrush"], true);
    app.ui.group_tools.clear();
    assert_eq!(after(&mut app, Key::L, Modifiers::NONE), Tool::Lasso);
}

#[test]
fn a_letter_with_every_tool_hidden_and_a_hidden_tools_own_key_do_nothing() {
    let mut app = new_app();
    app.run("prefs.set", json!({"path": "shortcuts.tools.select.brush", "value": "F6"})).unwrap();
    for (off, k, f6) in [(true, Tool::Move, Tool::Move), (false, Tool::Frame, Tool::Brush)] {
        hide(&mut app, &["Frame", "Brush"], off);
        use_tool(&mut app, Tool::Move);
        assert_eq!(after(&mut app, Key::K, Modifiers::SHIFT), k, "Shift+K, off: {off}");
        use_tool(&mut app, Tool::Move);
        assert_eq!(after(&mut app, Key::K, Modifiers::NONE), k, "K, off: {off}");
        use_tool(&mut app, Tool::Move);
        assert_eq!(after(&mut app, Key::F6, Modifiers::NONE), f6, "F6, off: {off}");
    }
}

fn further(app: &mut PhotocraftApp, tool: Tool, keys: &[&str]) {
    app.run("edit.keyboardShortcuts", json!({"alternates": {crate::tool_shortcuts::id(tool): keys}, "checkMenuKeys": false})).unwrap();
    testing::frame(app);
}

/// K is Frame's main key and Move's further key: with Frame hidden, K still selects Move (#21295).
#[test]
fn a_visible_tool_keeps_the_further_letter_it_shares_with_a_hidden_tool() {
    let mut app = new_app();
    further(&mut app, Tool::Move, &["K"]);
    hide(&mut app, &["Frame"], true);
    use_tool(&mut app, Tool::Brush);
    app.ui.group_tools.clear();
    assert_eq!(after(&mut app, Key::K, Modifiers::NONE), Tool::Move);
}

/// X only Brush has, and F10 is no letter while Brush shares B: both are bound apart from Brush's own command (#21295).
#[test]
fn a_hidden_tools_further_keys_do_nothing() {
    let mut app = new_app();
    further(&mut app, Tool::Brush, &["X", "F10"]);
    for (off, want) in [(false, Tool::Brush), (true, Tool::Move)] {
        hide(&mut app, &["Brush"], off);
        for key in [Key::X, Key::F10] {
            use_tool(&mut app, Tool::Move);
            assert_eq!(after(&mut app, key, Modifiers::NONE), want, "{key:?}, off: {off}");
        }
    }
}
