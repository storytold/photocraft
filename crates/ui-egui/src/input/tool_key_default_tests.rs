use super::{Key, Modifiers, PhotocraftApp, Tool};
use crate::panels::toolbar::TOOL_SECTIONS;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::spring_tools::key_of;
use std::collections::HashSet;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

/// A fresh app enters each default letter group at its first toolbar tool under either preference.
#[test]
fn fresh_tool_letters_pick_the_first_tool_in_toolbar_order() {
    for shift_switch in [true, false] {
        let mut h = app_harness(app());
        h.state_mut().session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        let mut checked = HashSet::new();
        for tool in TOOL_SECTIONS.iter().flat_map(|section| section.iter()).flat_map(|slot| slot.iter()).copied() {
            let Some(key) = key_of(tool.key()) else { continue };
            if !checked.insert(key) {
                continue;
            }
            // Nothing is remembered from the letters before.
            h.state_mut().ui.group_tools.clear();
            h.state_mut().ui.tool = if tool.key() == Tool::Move.key() { Tool::Brush } else { Tool::Move };
            tap(&mut h, key, Modifiers::NONE);
            assert_eq!(h.state().ui.tool, tool, "{key:?}, Shift switch: {shift_switch}");
        }
        assert_eq!(checked, Tool::ALL.into_iter().filter_map(|tool| key_of(tool.key())).collect::<HashSet<_>>());
    }
}

/// A remembered Magic Wand takes precedence over the fresh W default, even when hidden.
#[test]
fn plain_w_returns_to_the_remembered_magic_wand() {
    for hidden in [false, true] {
        let mut h = app_harness(app());
        if hidden {
            h.state_mut().session.edit_prefs(|prefs| prefs.toolbar.hidden = vec!["MagicWand".to_owned()]);
        }
        h.state_mut().ui.tool = Tool::MagicWand;
        h.run_steps(2);
        tap(&mut h, Key::B, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Brush);
        tap(&mut h, Key::W, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::MagicWand, "hidden: {hidden}");
    }
}

/// Shift+W follows the flyout order and wraps. With the default preference, plain W keeps
/// the current tool when it already belongs to the group.
#[test]
fn shift_w_cycles_in_toolbar_order() {
    let mut h = app_harness(app());
    h.state_mut().ui.tool = Tool::ObjectSelection;

    for expected in [Tool::QuickSelection, Tool::MagicWand, Tool::ObjectSelection] {
        tap(&mut h, Key::W, Modifiers::SHIFT);
        assert_eq!(h.state().ui.tool, expected);
    }
    tap(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::ObjectSelection);
}

#[test]
fn remapped_first_tool_is_skipped_by_its_default_letter() {
    let mut app = app();
    app.run("prefs.set", serde_json::json!({"path": "shortcuts.tools.select.objectSelection", "value": "F6"})).unwrap();
    let mut h = app_harness(app);
    tap(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::QuickSelection);
    tap(&mut h, Key::F6, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::ObjectSelection);
}

/// Photoshop lets tools share a key: a tool given another group's letter joins that group. Shift+letter steps
/// through all of them in toolbar order, the plain letter keeps the group's tool, and the tool's old letter no
/// longer picks it.
#[test]
fn a_tool_given_another_groups_letter_joins_the_group() {
    let mut app = app();
    app.run("prefs.set", serde_json::json!({"path": "shortcuts.tools.select.move", "value": "B"})).unwrap();
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Zoom;
    let mut seen = Vec::new();
    for _ in 0..6 {
        tap(&mut h, Key::B, Modifiers::SHIFT);
        seen.push(h.state().ui.tool);
    }
    assert_eq!(seen, [Tool::Move, Tool::Brush, Tool::Pencil, Tool::ColorReplacement, Tool::MixerBrush, Tool::Move]);
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Move, "the plain letter keeps the group's tool with the Shift preference on");
    tap(&mut h, Key::V, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Artboard, "V is left to the tools that still have it");
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Move, "B comes back to the tool it last picked");
}

/// The same from the other end of the toolbar (the Hand Tool comes after the brushes), with the Shift
/// preference off: the plain key cycles every tool that has it.
#[test]
fn tools_sharing_a_letter_cycle_on_the_plain_key_without_the_shift_preference() {
    let mut app = app();
    app.run("prefs.set", serde_json::json!({"path": "shortcuts.tools.select.hand", "value": "B"})).unwrap();
    let mut h = app_harness(app);
    h.state_mut().session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = false);
    h.state_mut().ui.tool = Tool::Zoom;
    let mut seen = Vec::new();
    for _ in 0..6 {
        tap(&mut h, Key::B, Modifiers::NONE);
        seen.push(h.state().ui.tool);
    }
    assert_eq!(seen, [Tool::Brush, Tool::Pencil, Tool::ColorReplacement, Tool::MixerBrush, Tool::Hand, Tool::Brush]);
    tap(&mut h, Key::H, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush, "H has no tool left");
}

/// Two tools moved onto one key that is no tool letter share it too. Shift+F6 is Feather, so the plain key steps
/// through them under either preference: nothing else could reach the second tool.
#[test]
fn tools_given_the_same_function_key_take_turns() {
    for shift_switch in [true, false] {
        let mut app = app();
        for tool in ["move", "hand"] {
            app.run("prefs.set", serde_json::json!({"path": format!("shortcuts.tools.select.{tool}"), "value": "F6"})).unwrap();
        }
        let mut h = app_harness(app);
        h.state_mut().session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        h.state_mut().ui.tool = Tool::Zoom;
        let mut seen = Vec::new();
        for _ in 0..3 {
            tap(&mut h, Key::F6, Modifiers::NONE);
            seen.push(h.state().ui.tool);
        }
        assert_eq!(seen, [Tool::Move, Tool::Hand, Tool::Move], "Shift switch: {shift_switch}");
    }
}

/// A key with modifiers is no shared key: it selects exactly its tool.
#[test]
fn a_tool_key_with_modifiers_selects_its_one_tool() {
    let mut app = app();
    for (tool, key) in [("hand", "Ctrl+Alt+F6"), ("zoom", "Ctrl+Alt+F7")] {
        app.run("prefs.set", serde_json::json!({"path": format!("shortcuts.tools.select.{tool}"), "value": key})).unwrap();
    }
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    tap(&mut h, Key::F6, Modifiers::CTRL | Modifiers::ALT);
    assert_eq!(h.state().ui.tool, Tool::Hand);
    tap(&mut h, Key::F7, Modifiers::CTRL | Modifiers::ALT);
    assert_eq!(h.state().ui.tool, Tool::Zoom);
    tap(&mut h, Key::F6, Modifiers::CTRL | Modifiers::ALT);
    assert_eq!(h.state().ui.tool, Tool::Hand);
}
