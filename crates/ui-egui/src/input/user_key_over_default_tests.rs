//! A key the user gave a command runs that command, also when another command has it by default.

use egui_kittest::Harness;
use serde_json::{Value, json};

use super::tests::{app_harness, click, tap};
use super::{command_rows, overrides, set_dry_run, take_log};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The app with `bindings` saved while the commands that have those keys by default keep them, as after an update that
/// brought the defaults. The keys only name their command (`set_dry_run`).
fn app_with(mut bindings: Value) -> AppHarness {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    bindings["removeConflicts"] = json!(false);
    bindings["allowUnknown"] = json!(true);
    session.execute("edit.keyboardShortcuts", bindings).unwrap();
    let h = app_harness(PhotocraftApp::new(session, Services::default()));
    set_dry_run(&h.ctx, true);
    take_log(&h.ctx);
    h
}

/// The app of [`app_with`] after a click into the canvas. The keyboard focus is there from then on, and the key of a
/// view command, such as 100%, comes before the app's own keys.
fn canvas_with(bindings: Value) -> AppHarness {
    let mut h = app_with(bindings);
    let canvas = h.state().last_canvas_rect.center();
    click(&mut h, canvas);
    assert!(craft::ui::runtime::focus::focused_rec(&h.ctx).is_some(), "the canvas has the keyboard focus");
    take_log(&h.ctx);
    h
}

/// The commands `key` runs.
fn fired(h: &mut AppHarness, key: &str) -> Vec<String> {
    let key = crate::shortcuts::parse(key).unwrap();
    tap(h, key.logical_key, key.modifiers);
    take_log(&h.ctx).into_iter().map(|(id, _)| id).collect()
}

/// The key the menu row of `command` shows.
fn shown(h: &AppHarness, command: &str) -> Option<String> {
    let rows = crate::menus::menu_rows(h.state());
    rows.into_iter().find(|row| row.command.id == command).unwrap().shortcut.map(|chord| chord.portable())
}

#[test]
fn a_key_the_user_gave_a_command_does_not_run_the_one_that_has_it_by_default() {
    // Commands of the app's catalog both ways round, then one of the runtime's commands on each side.
    for (command, key, default_of) in [
        ("image.duplicate", "Cmd+Alt+2", "select.loadLuminosity"),
        ("select.loadLuminosity", "Cmd+I", "image.adjustments.invert"),
        ("image.duplicate", "Cmd+0", "view.fitOnScreen"),
        ("view.fitOnScreen", "Cmd+I", "image.adjustments.invert"),
    ] {
        assert_eq!(crate::shortcuts::default_shortcut(default_of).as_deref(), Some(key));
        for bindings in [json!({"set": {command: key}}), json!({"alternates": {command: [key]}})] {
            let mut h = canvas_with(bindings.clone());
            assert_eq!(fired(&mut h, key), [command], "{bindings}");
        }
    }
}

#[test]
fn the_menu_shows_the_key_beside_the_users_command_only() {
    let h = app_with(json!({"set": {"image.duplicate": "Cmd+0", "layer.renameLayer": "Cmd+I"}}));
    for (command, key) in [("image.duplicate", "Cmd+0"), ("layer.renameLayer", "Cmd+I")] {
        assert_eq!(shown(&h, command).as_deref(), Some(key), "{command}");
    }
    for command in ["view.fitOnScreen", "image.adjustments.invert"] {
        assert_eq!(shown(&h, command), None, "{command}");
    }
}

#[test]
fn the_other_command_keeps_its_other_keys() {
    // Paste has F4 as a further key and Select > Inverse has Shift+F7.
    let mut h = app_with(json!({"set": {"image.duplicate": "F4", "layer.renameLayer": "Shift+F7"}}));
    assert_eq!(fired(&mut h, "F4"), ["image.duplicate"]);
    assert_eq!(fired(&mut h, "Shift+F7"), ["layer.renameLayer"]);
    assert_eq!(fired(&mut h, "Cmd+Shift+I"), ["select.inverse"]);
    assert_eq!(shown(&h, "edit.paste").as_deref(), Some("Cmd+V"));
}

/// The Shift+letter step of a tool group and the Brush Smoothing keys are known to their catalog rows only. A command
/// that no menu lists can be given such a key.
#[test]
fn a_default_key_that_only_the_row_knows_gives_way_too() {
    let mut h = app_with(json!({"set": {"tool.reset": "Alt+5", "tool.resetAll": "Shift+G"}}));
    crate::tool_memory::select(h.state_mut(), Tool::Brush);
    h.run_steps(2);
    let state = |h: &AppHarness| (h.state().ui.tool, h.state().session.tools.brush.smoothing.amount);
    let before = state(&h);
    for (command, key) in [("tool.reset", "Alt+5"), ("tool.resetAll", "Shift+G")] {
        assert_eq!(crate::shortcuts::default_shortcut(command), None);
        assert_eq!(fired(&mut h, key), [command], "{key}");
        assert_eq!(state(&h), before, "{key} sets no smoothing and picks no tool");
    }
    fired(&mut h, "Alt+6");
    assert_eq!(state(&h), (Tool::Brush, 0.6), "the other steps keep theirs");
}

/// Use Legacy Channel Shortcuts gives the commands with a digit key their keys anew.
#[test]
fn a_key_the_user_gave_a_command_stays_with_it_with_the_legacy_channel_keys_on() {
    let mut h = canvas_with(json!({"set": {"image.duplicate": "Cmd+Alt+0"}}));
    assert!(photocraft_engine::prefs::default_alternates("view.actualPixels").any(|key| key == "Cmd+Alt+0"));
    for legacy in [false, true] {
        h.state_mut().session.edit_prefs(|prefs| prefs.use_legacy_channel_shortcuts = legacy);
        h.run_steps(2);
        assert_eq!(super::legacy_channel_keys_on(h.state()), legacy);
        assert_eq!(fired(&mut h, "Cmd+Alt+0"), ["image.duplicate"], "legacy channel keys: {legacy}");
    }
}

/// A key that binds nothing takes no default away: one of a tool whose keys are off, and a further key past those a
/// command answers to, as a hand-edited settings file can hold.
#[test]
fn a_key_that_is_saved_but_not_bound_takes_no_default_away() {
    let mut h = app_with(json!({"set": {"tools.select.blur": "Q"}}));
    crate::tool_memory::select(h.state_mut(), Tool::Move);
    // A tool's own key picks the tool and runs no command.
    for (off, runs, picked) in [(true, vec!["select.editInQuickMaskMode"], Tool::Move), (false, vec![], Tool::Blur)] {
        h.state_mut().run("edit.toolbar", json!({"reset": true, "extras": [["Blur"]], "disableHiddenShortcuts": off})).unwrap();
        h.run_steps(2);
        take_log(&h.ctx);
        assert_eq!(fired(&mut h, "Q"), runs, "the hidden tool's keys are off: {off}");
        assert_eq!(h.state().ui.tool, picked, "the hidden tool's keys are off: {off}");
    }

    let mut h = app_with(json!({}));
    h.state_mut().session.edit_prefs(|prefs| {
        let keys = (1..=photocraft_engine::prefs::MAX_ALTERNATES).map(|n| format!("Cmd+Alt+Shift+F{n}")).chain(["Cmd+I".into()]);
        prefs.alternate_shortcuts.insert("view.fitOnScreen".into(), keys.collect());
    });
    h.run_steps(2);
    assert_eq!(fired(&mut h, "Cmd+I"), ["image.adjustments.invert"]);
    assert_eq!(fired(&mut h, "Cmd+Alt+Shift+F8"), ["view.fitOnScreen"]);
}

/// Nothing takes a default away here: a key saved for a command that does not exist, a key used inside a workspace, a
/// letter two tools share, and a key the user gave both commands.
#[test]
fn a_default_key_stays_where_no_other_command_was_given_it() {
    let mut h = app_with(json!({"set": {"no.such.command": "Cmd+I", "selectMask.hand": "Q"}}));
    assert_eq!(fired(&mut h, "Cmd+I"), ["image.adjustments.invert"]);
    assert_eq!(fired(&mut h, "Q"), ["select.editInQuickMaskMode"]);

    let gradient = crate::tool_shortcuts::id(Tool::Gradient);
    assert_eq!(crate::shortcuts::default_shortcut(&gradient).as_deref(), Some("G"));
    let h = app_with(json!({"set": {"tools.select.move": "G", "image.duplicate": "Cmd+Alt+2", "select.loadLuminosity": "Cmd+Alt+2"}}));
    let bound = overrides(h.state(), &command_rows(h.state()));
    assert!(bound.get(&gradient).is_none(), "Move and Gradient share G");
    assert!(!bound.get("select.loadLuminosity").is_some_and(<[String]>::is_empty), "both commands were given the key");
}
