//! A key the user gave a command runs that command, also when another command has it by default.

use egui_kittest::Harness;
use serde_json::{Value, json};

use super::tests::{app_harness, tap};
use super::{command_rows, overrides, set_dry_run, take_log};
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
            let mut h = app_with(bindings.clone());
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

/// Nothing takes a default away here: a key saved for a command that does not exist, a key used inside a workspace, a
/// letter two tools share, and a key the user gave both commands.
#[test]
fn a_default_key_stays_where_no_other_command_was_given_it() {
    let mut h = app_with(json!({"set": {"no.such.command": "Cmd+I", "selectMask.hand": "Q"}}));
    assert_eq!(fired(&mut h, "Cmd+I"), ["image.adjustments.invert"]);
    assert_eq!(fired(&mut h, "Q"), ["select.editInQuickMaskMode"]);

    let gradient = crate::tool_shortcuts::id(crate::state::Tool::Gradient);
    assert_eq!(crate::shortcuts::default_shortcut(&gradient).as_deref(), Some("G"));
    let h = app_with(json!({"set": {"tools.select.move": "G", "image.duplicate": "Cmd+Alt+2", "select.loadLuminosity": "Cmd+Alt+2"}}));
    let bound = overrides(h.state(), &command_rows(h.state()));
    assert!(bound.get(&gradient).is_none(), "Move and Gradient share G");
    assert!(!bound.get("select.loadLuminosity").is_some_and(<[String]>::is_empty), "both commands were given the key");
}
