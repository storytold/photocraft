//! #14308: in Edit › Keyboard Shortcuts a tool refuses any key but a letter A-Z, with the reference application's
//! message, and keeps its key; `edit.keyboardShortcuts {"set": …}` refuses the same for tool ids. Menu commands, held
//! tools and the other rows filed under Tools keep today's rules.

use craft::keymap::{Binding, CommandRef};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::shortcut_capture_tests::{harness, tap};
use super::shortcuts::draft_keymap;
use crate::PhotocraftApp;

const RULE: &str = "is an invalid shortcut.  You can only use A-Z for tool shortcuts.";
const MOVE: &str = "tools.select.move";

/// What the dialog's rule says of `key` for `id`'s row.
fn accept(app: &PhotocraftApp, id: &str, key: &str) -> Result<(), String> {
    let keymap = draft_keymap(app);
    let def = keymap.bindable(&CommandRef::new(id)).unwrap_or_else(|| panic!("a row for {id}"));
    super::shortcuts::tool_key(def, &Binding::parse(key).unwrap())
}

fn move_keys(app: &PhotocraftApp) -> Vec<Binding> {
    app.prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.bindings(&CommandRef::new(MOVE))
}

/// Selects the Move Tool row and starts replacing its key from the detail pane.
fn replace_move(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().prefs_rt.shortcuts.as_mut().expect("the dialog is open").state.select(&CommandRef::new(MOVE));
    h.run_steps(2);
    let replace = h
        .query_all_by_label_contains(" for Move Tool")
        .find(|node| {
            node.accesskit_node().label().is_some_and(|label| label.starts_with("Replace ") && label.trim_end_matches('…').ends_with(" for Move Tool"))
        })
        .expect("the detail pane offers to replace the Move Tool's key");
    replace.click();
    h.run_steps(2);
}

#[test]
fn a_tool_refuses_a_key_other_than_a_letter_and_keeps_its_key() {
    let cases = [
        (Key::B, Modifiers::COMMAND, "Cmd+B"),
        (Key::F5, Modifiers::NONE, "F5"),
        (Key::Num1, Modifiers::NONE, "1"),
        (Key::B, Modifiers::ALT, "Alt+B"),
        (Key::Comma, Modifiers::NONE, ","),
    ];
    for (key, mods, text) in cases {
        let mut h = harness();
        crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
        h.run_steps(2);
        let before = move_keys(h.state());
        replace_move(&mut h);
        tap(&mut h, key, mods);
        let shown: Vec<String> = h.query_all_by_label_contains(RULE).filter_map(|node| node.accesskit_node().label()).collect();
        assert!(!shown.is_empty(), "{text}: the dialog shows the rule's message");
        assert_eq!(move_keys(h.state()), before, "{text}: the Move Tool keeps its key");
        let session = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open");
        assert!(session.keymap.overrides().is_empty(), "{text}: nothing is modified");
    }
}

#[test]
fn the_message_names_the_key_pressed() {
    let h = harness();
    let shown = Binding::parse("F5").unwrap().trigger.display(craft::keymap::Platform::current());
    assert_eq!(accept(h.state(), MOVE, "F5"), Err(format!("{shown} {RULE}")));
    assert_eq!(photocraft_engine::prefs::INVALID_TOOL_KEY.replace("{key}", "F5"), format!("F5 {RULE}"), "the engine's text is the same");
}

#[test]
fn letters_stay_accepted_for_a_tool() {
    let h = harness();
    for key in ["B", "Shift+B", "Z", "A"] {
        assert_eq!(accept(h.state(), MOVE, key), Ok(()), "{key}");
    }
}

#[test]
fn rows_that_are_not_tools_keep_their_rules() {
    let h = harness();
    // Rows filed under Tools that are not tools, and a menu command with an F-key.
    for (id, key) in [("tools.swapColors", "1"), ("tools.defaultColors", "Alt+D"), ("tools.increaseBrushSize", "]"), ("file.open", "F5")] {
        assert_eq!(accept(h.state(), id, key), Ok(()), "{id} {key}");
    }
}

#[test]
fn edit_keyboard_shortcuts_set_refuses_the_same_keys_for_a_tool() {
    let mut h = harness();
    for key in ["Cmd+B", "Ctrl+B", "F5", "1", "Alt+B", ","] {
        let err = h.state_mut().run("edit.keyboardShortcuts", json!({"set": {MOVE: key}})).expect_err(key).to_string();
        assert!(err.contains(RULE), "{key}: {err}");
        assert!(h.state().session.prefs().shortcuts.is_empty(), "{key}: nothing changed");
    }
    let err = h.state_mut().run("edit.keyboardShortcuts", json!({"alternates": {MOVE: ["F7"]}})).expect_err("an alternate F7").to_string();
    assert!(err.contains(RULE), "{err}");
    for key in ["K", "Shift+K"] {
        h.state_mut().run("edit.keyboardShortcuts", json!({"set": {MOVE: key}})).unwrap_or_else(|e| panic!("{key}: {e}"));
    }
    // Removing the key or going back to the default stays allowed, and odd values never panic.
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {MOVE: ""}})).unwrap();
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {MOVE: null}})).unwrap();
    for value in [json!(5), json!("Shift+"), json!("+")] {
        let _ = h.state_mut().run("edit.keyboardShortcuts", json!({"set": {MOVE: value}}));
    }
}

/// The dialog's rule and the engine's give the same answer for every tool row, so `edit.keyboardShortcuts` can't give
/// a tool a key the dialog calls invalid, or the other way round.
#[test]
fn the_dialog_and_the_engine_refuse_the_same_tool_keys() {
    use photocraft_engine::prefs::{BindKind, bindable_items, tool_key_allowed};
    let h = harness();
    let keymap = draft_keymap(h.state());
    let mut differ = Vec::new();
    let mut tools = 0;
    for (id, .., kind) in bindable_items() {
        let Some(def) = keymap.bindable(&CommandRef::new(id)) else { continue };
        tools += usize::from(kind == BindKind::Tool);
        for key in ["A", "Shift+J", "Alt+1", "F5", "Cmd+B", "1"] {
            let dialog = super::shortcuts::tool_key(def, &Binding::parse(key).unwrap()).is_err();
            let engine = kind == BindKind::Tool && !tool_key_allowed(key);
            if dialog != engine {
                differ.push(format!("{id} {key}: dialog refuses {dialog}, engine refuses {engine}"));
            }
        }
    }
    assert!(tools > 50, "the dialog has a row for the tools ({tools})");
    assert!(differ.is_empty(), "{} disagreements:\n{}", differ.len(), differ.join("\n"));
}
