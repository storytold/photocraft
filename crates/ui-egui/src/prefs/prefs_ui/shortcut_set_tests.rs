//! Edit › Keyboard Shortcuts › Set through the dialog's session: a set made in the dialog is saved
//! with OK and in use, an action's function key travels with every set, and a set saves no action
//! keys. Making, choosing and deleting sets is craft-keymap's `Profiles` and the dialog's own.

use craft::keymap::{Binding, CommandRef, Overrides, Policy};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use photocraft_engine::shortcut_sets::{DEFAULTS_NAME, ShortcutSet, modified};
use serde_json::json;

use super::shortcut_capture_tests::{harness, tap};
use super::shortcuts::{press_ok, rebind};
use crate::PhotocraftApp;

/// Makes the dialog's draft use the set `name`, as choosing it in the Set row does.
fn choose(app: &mut PhotocraftApp, name: &str) {
    let session = app.prefs_rt.shortcuts.as_mut().expect("the dialog is open");
    let builtins = [(DEFAULTS_NAME, Overrides::new())];
    session.profiles.select(name, &builtins).unwrap();
    let overrides = session.profiles.active_overrides(&builtins).clone();
    session.keymap.set_overrides(overrides);
}

fn open(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
}

fn ok(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
}

/// A set made in the dialog is saved with OK, becomes the set in use, and its keys run.
#[test]
fn sets_saved_in_the_dialog_persist_and_the_active_sets_keys_run() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    open(&mut h);
    // An edit in the dialog, then New Set… with a name: the set holds the edited bindings.
    rebind(h.state_mut(), &CommandRef::new("edit.copy"), Binding::parse("F9").unwrap(), Policy::Steal).unwrap();
    {
        let session = h.state_mut().prefs_rt.shortcuts.as_mut().unwrap();
        let builtins = [(DEFAULTS_NAME, Overrides::new())];
        let overrides = session.keymap.overrides().clone();
        assert_eq!(session.profiles.save_as("Painting", overrides, &builtins).unwrap(), "Painting");
        // The built-in's name is refused.
        assert!(session.profiles.save_as(DEFAULTS_NAME, Overrides::new(), &builtins).is_err());
    }
    // Nothing is saved before OK.
    assert!(h.state().session.prefs().shortcut_sets.is_empty());
    ok(&mut h);
    let p = h.state().session.prefs();
    assert_eq!((p.shortcut_set.as_str(), p.shortcuts.get("edit.copy").map(String::as_str)), ("Painting", Some("F9")));
    assert_eq!(p.shortcut_sets["Painting"].shortcuts.get("edit.copy").map(String::as_str), Some("F9"));
    assert!(!modified(p), "the bindings are the set's");
    // The active set's key runs the command.
    crate::shortcut_dispatch::set_dry_run(&ctx, true);
    tap(&mut h, Key::F9, Modifiers::NONE);
    let log = crate::shortcut_dispatch::take_log(&ctx);
    assert!(log.iter().any(|(id, _)| id == "edit.copy"), "{log:?}");

    // Choosing the defaults and deleting the set wait for OK too; the bindings stay as they were chosen.
    open(&mut h);
    choose(h.state_mut(), DEFAULTS_NAME);
    {
        let session = h.state_mut().prefs_rt.shortcuts.as_mut().unwrap();
        let builtins = [(DEFAULTS_NAME, Overrides::new())];
        session.profiles.delete("Painting", &builtins).unwrap();
    }
    assert!(!h.state().session.prefs().shortcut_sets.is_empty(), "not before OK");
    ok(&mut h);
    let p = h.state().session.prefs();
    assert!(p.shortcut_sets.is_empty() && p.shortcut_set.is_empty());
    assert!(p.shortcuts.is_empty(), "the defaults' bindings are in use: {:?}", p.shortcuts);
}

/// #7004: an action's F-key belongs to the action, so picking another set in the dialog keeps it
/// (as `useSet` does) and assigning one doesn't mark the set modified.
#[test]
fn the_set_dropdown_keeps_action_function_keys_like_use_set() {
    let mut h = harness();
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"edit.copy": "F9"}, "saveSet": "A"})).unwrap();
    // B, from a settings file written before sets left action keys out: it holds an old key for
    // the action, and gives F2 to a command.
    h.state_mut().session.edit_prefs(|p| {
        let b = ShortcutSet {
            shortcuts: [("actions.play:Sepia".to_string(), "F5".to_string()), ("layer.renameLayer".to_string(), "F2".to_string())].into(),
            alternate_shortcuts: Default::default(),
        };
        p.shortcut_sets.insert("B".into(), b);
    });
    h.state_mut().run("edit.keyboardShortcuts", json!({"useSet": ""})).unwrap();
    sepia(&mut h);
    crate::actions::assign_shortcut(h.state_mut(), 0, "F2").unwrap();
    assert!(!modified(h.state().session.prefs()), "an action key doesn't modify the defaults");

    open(&mut h);
    choose(h.state_mut(), "A");
    let (shortcuts, _) = photocraft_engine::keymap_defs::overrides_to_prefs(h.state().prefs_rt.shortcuts.as_ref().unwrap().keymap.overrides());
    assert_eq!(shortcuts.get("edit.copy").map(String::as_str), Some("F9"), "A's keys are the draft's");
    ok(&mut h);
    let p = h.state().session.prefs();
    assert_eq!((p.shortcut_set.as_str(), p.shortcuts.get("edit.copy").map(String::as_str)), ("A", Some("F9")));
    assert_eq!(p.shortcuts.get("actions.play:Sepia").map(String::as_str), Some("F2"), "the action keeps its key");
    assert!(!modified(p));

    // Back to the defaults: the action's key stays.
    open(&mut h);
    choose(h.state_mut(), DEFAULTS_NAME);
    ok(&mut h);
    let p = h.state().session.prefs();
    assert!(p.shortcut_set.is_empty());
    assert_eq!(p.shortcuts.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>(), [("actions.play:Sepia", "F2")]);

    // B: what wins is what `useSet` gives: the action keeps F2, B's old action key is dropped and
    // its own F2 binding stays.
    open(&mut h);
    choose(h.state_mut(), "B");
    ok(&mut h);
    let mut engine = h.state().session.prefs().clone();
    photocraft_engine::shortcut_sets::load(&mut engine, &json!({"useSet": "B"})).unwrap();
    let p = h.state().session.prefs();
    assert_eq!(p.shortcuts, engine.shortcuts);
    assert_eq!(p.shortcuts.get("actions.play:Sepia").map(String::as_str), Some("F2"));
    assert_eq!(p.shortcuts.get("layer.renameLayer").map(String::as_str), Some("F2"));
    assert_eq!(p.shortcut_set, "B");
    assert!(p.shortcut_sets.values().all(|s| !s.shortcuts.keys().any(|k| k.starts_with("actions.play:"))), "OK saves no action key in a set");
}

/// A real edit still counts as a change of the set; saving it stores the set without the actions'
/// F-keys.
#[test]
fn an_edit_still_marks_the_set_modified_and_sets_save_no_action_keys() {
    let mut h = harness();
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"edit.copy": "F9"}, "saveSet": "A"})).unwrap();
    sepia(&mut h);
    crate::actions::assign_shortcut(h.state_mut(), 0, "F2").unwrap();
    assert!(!modified(h.state().session.prefs()), "A's keys are the bindings");
    open(&mut h);
    rebind(h.state_mut(), &CommandRef::new("edit.copy"), Binding::parse("F8").unwrap(), Policy::Steal).unwrap();
    ok(&mut h);
    let p = h.state().session.prefs();
    assert_eq!(p.shortcut_sets["A"].shortcuts, [("edit.copy".to_string(), "F8".to_string())].into(), "the set holds the edit and no action key");
    assert_eq!(p.shortcuts.get("actions.play:Sepia").map(String::as_str), Some("F2"));
    assert!(!modified(p), "OK saved the edit into the set in use");
    // An edit made through the engine, outside the set, is a modification.
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {"edit.cut": "F7"}})).unwrap();
    assert!(modified(h.state().session.prefs()));
}

#[test]
fn deleting_a_custom_set_waits_for_confirmation_and_dialog_ok() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = harness();
    h.state_mut().run("edit.keyboardShortcuts", json!({"set":{"edit.copy":"F9"},"saveSet":"Painting"})).unwrap();
    open(&mut h);
    h.run_steps(4);
    h.get_by_label("Delete").click();
    h.run_steps(3);
    let question = h.get_by_label("Delete the set “Painting”?");
    assert!(h.state().prefs_rt.shortcuts.as_ref().unwrap().profiles.sets().contains_key("Painting"));
    let cancel = std::iter::successors(question.parent(), |node| node.parent())
        .find_map(|scope| scope.query_by_label("Cancel"))
        .expect("the confirmation offers Cancel");
    cancel.click();
    h.run_steps(3);
    assert!(h.query_by_label("Delete the set “Painting”?").is_none(), "Cancel closes the confirmation");
    assert!(h.state().prefs_rt.shortcuts.as_ref().unwrap().profiles.sets().contains_key("Painting"));
}

/// Adds the action `Sepia` the keys above belong to.
fn sepia(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    use photocraft_engine::actions_cmds::ActionsExt;
    h.state_mut().session.actions_mut().list.push(photocraft_engine::actions_cmds::Action::new("Sepia", Vec::new())).unwrap();
}

/// The Lock Layers dialog's key is a default of the app's own catalog row: removing it in Keyboard Shortcuts and
/// pressing OK is saved, the key opens nothing, and the reopened list shows no key.
#[test]
fn a_key_removed_from_the_lock_layers_dialog_stays_removed() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    h.state_mut().run("file.new", json!({"width": 20, "height": 10})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let shifted = Modifiers { shift: true, ..Modifiers::COMMAND };
    let command = CommandRef::from(crate::layers_panel_ui::LayersMenuCommand::LockLayersDialog);
    let held = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.bindings(&command).len();
    let fired = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
        crate::shortcut_dispatch::set_dry_run(&ctx, true);
        let _ = crate::shortcut_dispatch::take_log(&ctx);
        tap(h, Key::Questionmark, shifted);
        crate::shortcut_dispatch::take_log(&ctx).iter().any(|(id, _)| *id == command.id)
    };
    assert!(fired(&mut h), "the default key runs the dialog's command");
    open(&mut h);
    assert_eq!(held(&h), 1);
    h.state_mut().prefs_rt.shortcuts.as_mut().unwrap().keymap.set_bindings(&command, Vec::new(), Policy::Steal).unwrap();
    ok(&mut h);
    assert!(h.state().session.prefs().shortcuts.contains_key(&command.id), "the removal is saved");
    assert!(!fired(&mut h), "the key opens nothing");
    open(&mut h);
    assert_eq!(held(&h), 0, "the reopened list shows no key");
}

/// #27199: N taken from Toggle Preview Mode for a tool, or cleared on its row, stays away after OK, also when the app starts
/// again with the saved settings. A further key added to the row keeps N.
#[test]
fn a_key_taken_from_toggle_preview_mode_stays_taken() {
    let preview = CommandRef::new(crate::tool_shortcuts::PREVIEW_MODE);
    let key = |text: &str| Binding::parse(text).unwrap();
    type Edit = fn(&mut PhotocraftApp);
    let edits: [(&str, Edit, usize); 3] = [
        ("taken", |app| drop(rebind(app, &CommandRef::new("tools.select.blur"), Binding::parse("N").unwrap(), Policy::Steal).unwrap()), 0),
        ("cleared", |app| set(app, Vec::new()), 0),
        ("a further key", |app| set(app, vec![Binding::parse("N").unwrap(), Binding::parse("F7").unwrap()]), 2),
    ];
    for (edit, change, keys) in edits {
        let mut h = harness();
        open(&mut h);
        change(h.state_mut());
        ok(&mut h);
        let saved = h.state().session.prefs().clone();
        let mut restarted = harness();
        restarted.state_mut().session.edit_prefs(|p| *p = saved);
        restarted.run_steps(4);
        for h in [&mut h, &mut restarted] {
            h.state_mut().run("file.new", json!({"width": 20, "height": 10})).unwrap();
            h.state_mut().ui.tool = crate::state::Tool::ObjectSelection;
            h.run_steps(2);
            let press = |pressed| egui::Event::Key { key: Key::N, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            h.event(press(true));
            h.run_steps(2);
            assert_eq!(h.state().ui.tool_options.object_show_all_objects, keys > 0, "{edit}: N down");
            h.event(press(false));
            h.run_steps(2);
            open(h);
            let held = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.bindings(&preview);
            assert_eq!((held.len(), held.contains(&key("N"))), (keys, keys > 0), "{edit}: the reopened list");
        }
    }

    fn set(app: &mut PhotocraftApp, keys: Vec<Binding>) {
        let command = CommandRef::new(crate::tool_shortcuts::PREVIEW_MODE);
        app.prefs_rt.shortcuts.as_mut().unwrap().keymap.set_bindings(&command, keys, Policy::Steal).unwrap();
    }
}
