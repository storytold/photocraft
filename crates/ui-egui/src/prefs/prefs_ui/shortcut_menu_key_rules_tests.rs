//! #14307: in Edit › Keyboard Shortcuts a menu command refuses a key with neither Ctrl (Cmd on macOS) nor an F-key,
//! with the reference application's message, and keeps its key; `edit.keyboardShortcuts {"set": …}` refuses the same.
//! Tools and the rows outside the menus keep any key.

use craft::keymap::{Binding, CommandRef};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::shortcut_capture_tests::{harness, tap};
use super::shortcuts::draft_keymap;
use crate::PhotocraftApp;

const RULE: &str = "is an invalid shortcut.  Menu commands must include Ctrl and/or an F-key in their shortcuts.";

/// What the dialog's rule says of `key` for `id`'s row.
fn accept(app: &PhotocraftApp, id: &str, key: &str) -> Result<(), String> {
    let keymap = draft_keymap(app);
    let def = keymap.bindable(&CommandRef::new(id)).unwrap_or_else(|| panic!("a row for {id}"));
    super::shortcuts::menu_command_key(def, &Binding::parse(key).unwrap())
}

fn open_keys(app: &PhotocraftApp) -> Vec<Binding> {
    app.prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.bindings(&CommandRef::new("file.open"))
}

/// Opens the dialog on File › Open and starts replacing its key from the detail pane.
fn replace_open(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.state_mut().prefs_rt.shortcuts.as_mut().expect("the dialog is open").state.select(&CommandRef::new("file.open"));
    h.run_steps(2);
    let replace = h
        .query_all_by_label_contains(" for Open")
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Replace ") && label.trim_end_matches('…').ends_with(" for Open")))
        .expect("the detail pane offers to replace Open's key");
    replace.click();
    h.run_steps(2);
}

#[test]
fn a_menu_command_refuses_a_key_without_ctrl_or_an_f_key_and_keeps_its_key() {
    for (key, mods, text) in [(Key::A, Modifiers::NONE, "A"), (Key::A, Modifiers::SHIFT, "Shift+A"), (Key::A, Modifiers::ALT, "Alt+A")] {
        let mut h = harness();
        crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
        h.run_steps(2);
        let before = open_keys(h.state());
        replace_open(&mut h);
        tap(&mut h, key, mods);
        let shown: Vec<String> = h.query_all_by_label_contains(RULE).filter_map(|node| node.accesskit_node().label()).collect();
        assert!(!shown.is_empty(), "{text}: the dialog shows the rule's message");
        let shown_key = Binding::parse(text).unwrap().trigger.display(craft::keymap::Platform::current());
        assert!(shown.iter().any(|label| label.contains(&format!("{shown_key} {RULE}"))), "{text}: the message names the key: {shown:?}");
        assert_eq!(open_keys(h.state()), before, "{text}: Open keeps its key");
        let session = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open");
        assert!(session.keymap.overrides().is_empty(), "{text}: nothing is modified");
    }
}

#[test]
fn the_message_is_the_reference_text_for_the_key_pressed() {
    let h = harness();
    assert_eq!(accept(h.state(), "file.open", "A"), Err(format!("A {RULE}")));
    assert_eq!(accept(h.state(), "file.newFromClipboard", "A"), Err(format!("A {RULE}")), "the key the issue measured");
    assert_eq!(photocraft_engine::prefs::INVALID_MENU_KEY.replace("{key}", "A"), format!("A {RULE}"), "the engine's text is the same");
}

#[test]
fn ctrl_and_f_keys_stay_accepted_for_a_menu_command() {
    let h = harness();
    for key in ["Cmd+A", "Cmd+Shift+A", "Cmd+Alt+A", "Ctrl+A", "F5", "Shift+F5", "Alt+F11", "Cmd+F12", "F1", "F15"] {
        assert_eq!(accept(h.state(), "file.open", key), Ok(()), "{key}");
    }
}

#[test]
fn tools_and_rows_outside_the_menus_keep_any_key() {
    let h = harness();
    // A tool, a Tools-filed row and commands outside the menus with bare default keys.
    for id in ["tools.select.move", "tools.swapColors", "tools.defaultColors", "tools.increaseBrushSize"] {
        assert_eq!(accept(h.state(), id, "A"), Ok(()), "{id}");
        assert_eq!(accept(h.state(), id, "Shift+A"), Ok(()), "{id}");
    }
    // A menu command keeps its own bare default (Select › Edit in Quick Mask Mode, Q).
    assert_eq!(accept(h.state(), "select.editInQuickMaskMode", "Q"), Ok(()));
    assert!(accept(h.state(), "select.editInQuickMaskMode", "A").is_err());
}

#[test]
fn edit_keyboard_shortcuts_set_refuses_the_same_keys_for_a_menu_command() {
    let mut h = harness();
    for key in ["A", "Shift+A", "Alt+A"] {
        let err = h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"file.open": key}})).expect_err(key).to_string();
        assert!(err.contains(&format!("{key} {RULE}")), "{key}: {err}");
        assert!(h.state().session.prefs().shortcuts.is_empty(), "{key}: nothing changed");
    }
    for key in ["Cmd+Shift+F11", "F11", "Shift+F12"] {
        h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"file.open": key}})).unwrap_or_else(|e| panic!("{key}: {e}"));
    }
    // Tools, rows outside the menus and a menu command's own default stay as today.
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"tools.select.move": "K", "tools.swapColors": "Shift+K"}})).unwrap();
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"select.editInQuickMaskMode": "Q"}})).unwrap();
    // The dialog's OK writes its whole table with `checkMenuKeys: false`: it checked each key as it was typed, and
    // a set it imported keeps today's handling (not measured).
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"file.open": "Shift+A"}, "checkMenuKeys": false})).unwrap();
    // Odd values are errors or no-ops as before, never a panic.
    for value in [json!(""), json!(5), json!(null), json!("Shift+"), json!("+")] {
        let _ = h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"file.open": value}}));
    }
}
