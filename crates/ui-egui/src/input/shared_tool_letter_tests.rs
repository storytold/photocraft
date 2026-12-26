//! A letter the user gives several tools (#14208): it enters their group, Shift+letter cycles it in
//! toolbar order, and a held letter springs, as with the default letters.

use super::{Key, Modifiers, PhotocraftApp, Tool};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use egui_kittest::Harness;
use serde_json::json;

/// Gives `key` to each tool of `tools`, as Edit › Keyboard Shortcuts saves it.
fn assign(app: &mut PhotocraftApp, key: &str, tools: &[Tool]) {
    for tool in tools {
        app.run("prefs.set", json!({"path": format!("shortcuts.{}", crate::tool_shortcuts::id(*tool)), "value": key})).unwrap();
    }
}

/// An app whose three lassos share Q, which Quick Mask gave up (what OK in the dialog leaves).
fn lassos_on_q(shift_switch: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign(&mut app, "Q", &[Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso]);
    app.session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    h
}

#[test]
fn shift_and_a_shared_letter_cycle_its_tools_in_toolbar_order() {
    let mut h = lassos_on_q(true);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    for want in [Tool::PolygonLasso, Tool::MagneticLasso, Tool::Lasso, Tool::PolygonLasso] {
        tap(&mut h, Key::Q, Modifiers::SHIFT);
        assert_eq!(h.state().ui.tool, want);
    }
    // With the Shift preference on, the plain letter keeps the group's tool.
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);
    // From another tool, the letter comes back to the group's last tool.
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);
    // The lassos' default L / Shift+L are gone with the reassignment; the defaults elsewhere still cycle.
    tap(&mut h, Key::W, Modifiers::NONE);
    tap(&mut h, Key::W, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::QuickSelection);
}

#[test]
fn without_the_shift_preference_the_shared_letter_cycles() {
    let mut h = lassos_on_q(false);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    for want in [Tool::PolygonLasso, Tool::MagneticLasso, Tool::Lasso] {
        tap(&mut h, Key::Q, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, want);
    }
}

#[test]
fn a_held_shared_letter_springs_back() {
    let mut h = lassos_on_q(true);
    h.event(egui::Event::Key { key: Key::Q, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    assert!(h.state().ui.spring.is_some());
    h.run_steps(30);
    h.event(egui::Event::Key { key: Key::Q, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.spring, None);
}

/// Q given to the lassos after the app has run frames (what OK in the dialog does): Shift+Q cycles them at once, the
/// dialog lists the row, and the row goes when the letter is no longer shared.
#[test]
fn a_letter_shared_while_the_app_runs_gets_its_row_at_once() {
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Default::default()));
    h.state_mut().ui.tool = Tool::Brush;
    let id = crate::shortcut_dispatch::next_in_group_id('Q');
    let listed = |app: &PhotocraftApp| crate::prefs_ui::shortcuts::draft_keymap(app).catalog().iter().any(|row| row.command.id == id);
    assert!(!listed(h.state()));

    h.state_mut().run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign(h.state_mut(), "Q", &[Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso]);
    h.run_steps(2);
    assert!(listed(h.state()), "the dialog lists the new row");
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    tap(&mut h, Key::Q, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);

    assign(h.state_mut(), "", &[Tool::PolygonLasso, Tool::MagneticLasso]);
    h.run_steps(2);
    assert!(!listed(h.state()), "the row goes with the shared letter");
}

/// A key only one tool has selects just that tool (#4086), and its default letter skips it.
#[test]
fn a_letter_one_tool_has_selects_only_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assign(&mut app, "N", &[Tool::PolygonLasso]);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    tap(&mut h, Key::N, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);
    tap(&mut h, Key::N, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);
    tap(&mut h, Key::L, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::SelectionBrush);
    for want in [Tool::Lasso, Tool::MagneticLasso, Tool::SelectionBrush] {
        tap(&mut h, Key::L, Modifiers::SHIFT);
        assert_eq!(h.state().ui.tool, want);
    }
}

/// L given explicitly to Polygonal Lasso, whose group mates keep L by default: L still cycles all four.
#[test]
fn a_group_default_letter_assigned_explicitly_keeps_cycling() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assign(&mut app, "L", &[Tool::PolygonLasso]);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    tap(&mut h, Key::L, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::SelectionBrush);
    for want in [Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso, Tool::SelectionBrush] {
        tap(&mut h, Key::L, Modifiers::SHIFT);
        assert_eq!(h.state().ui.tool, want);
    }
}

/// Q is held for Lasso when the binding moves Lasso off Q: the key-up still releases the Q its press
/// stored, so the spring gives the previous tool back.
#[test]
fn a_binding_change_while_held_still_releases_the_letter() {
    let mut h = lassos_on_q(true);
    h.event(egui::Event::Key { key: Key::Q, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    assert_eq!(h.state().ui.spring.as_ref().map(|s| s.keys.clone()), Some(vec!['Q']));
    assign(h.state_mut(), "N", &[Tool::Lasso]);
    h.run_steps(30);
    h.event(egui::Event::Key { key: Key::Q, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    assert_eq!(h.state().ui.spring, None);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

/// The Shift+letter row of a default letter names the tools that letter cycles now.
fn next_in_group_label(app: &PhotocraftApp, letter: char) -> Option<String> {
    let id = crate::shortcut_dispatch::next_in_group_id(letter);
    crate::shortcut_dispatch::command_rows(app).into_iter().find(|r| r.command.id == id).map(|r| r.label)
}

/// B given to the three lassos and taken from the brushes: Shift+B's row names Lasso, keeps its id and
/// binding, and the rows of letters nobody changed keep their labels.
#[test]
fn a_reassigned_default_letter_names_the_tools_it_cycles() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assert_eq!(next_in_group_label(&app, 'B').as_deref(), Some("Next Brush Tool"));
    let brushes: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.key() == 'B').collect();
    assign(&mut app, "", &brushes);
    assign(&mut app, "B", &[Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso]);
    assert_eq!(next_in_group_label(&app, 'B').as_deref(), Some("Next Lasso Tool (B)"));
    let id = crate::shortcut_dispatch::next_in_group_id('B');
    let row = crate::shortcut_dispatch::command_rows(&app).into_iter().find(|r| r.command.id == id).unwrap();
    assert_eq!(row.defaults, craft::keymap::Binding::parse("Shift+B").into_iter().collect::<Vec<_>>());
    assert_eq!(next_in_group_label(&app, 'W').as_deref(), Some("Next Object Selection Tool"));
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Move;
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    tap(&mut h, Key::B, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::PolygonLasso);
}

/// The default keys of the row `id` among the app's catalog rows.
fn row_defaults(app: &PhotocraftApp, id: &str) -> Option<Vec<craft::keymap::Binding>> {
    crate::shortcut_dispatch::command_rows(app).into_iter().find(|r| r.command.id == id).map(|r| r.defaults)
}

/// F given to Lasso and Polygonal Lasso after Change Screen Mode gave it up: their row takes no Shift+F, which stays
/// Cycle Screen Mode Backward's, so Shift+F leaves the tool alone.
#[test]
fn a_shared_letter_row_leaves_a_shift_letter_another_command_has() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.view.screenMode.cycle", "value": ""})).unwrap();
    assign(&mut app, "F", &[Tool::Lasso, Tool::PolygonLasso]);
    let id = crate::shortcut_dispatch::next_in_group_id('F');
    assert_eq!(row_defaults(&app, &id), Some(Vec::new()), "Shift+F is Cycle Screen Mode Backward's");
    let keymap = crate::prefs_ui::shortcuts::draft_keymap(&app);
    let holders: Vec<String> = keymap.holders(&craft::keymap::Chord::parse("Shift+F").unwrap()).into_iter().map(|c| c.id).collect();
    assert_eq!(holders, ["view.screenMode.cycleBack"], "no clash on Shift+F");
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    tap(&mut h, Key::F, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    tap(&mut h, Key::F, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::Lasso, "Shift+F does not step the tools");
}

/// A Shift+letter the user gave another command (the bindings of the shortcut set in use) stays that command's; once
/// the key is free again the shared letter's row takes it.
#[test]
fn a_shared_letter_row_leaves_a_shift_letter_the_user_assigned() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    app.run("prefs.set", json!({"path": "shortcuts.image.duplicate", "value": "Shift+Q"})).unwrap();
    assign(&mut app, "Q", &[Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso]);
    let id = crate::shortcut_dispatch::next_in_group_id('Q');
    assert_eq!(row_defaults(&app, &id), Some(Vec::new()));
    app.run("prefs.set", json!({"path": "shortcuts.image.duplicate", "value": ""})).unwrap();
    assert_eq!(row_defaults(&app, &id), Some(craft::keymap::Binding::parse("Shift+Q").into_iter().collect()));
}

/// Gives `tool` the further key `key`, as the dialog's second key row saves it.
fn assign_further(app: &mut PhotocraftApp, key: &str, tool: Tool) {
    let id = crate::tool_shortcuts::id(tool);
    app.run("edit.keyboardShortcuts", json!({"alternates": {id: [key]}})).unwrap();
}

/// B as a further key of Blur, whose main key is Q: Blur is in the brushes' B group, and Q, which only it has, still
/// selects just it (#21295).
#[test]
fn a_further_key_joins_its_letters_group_and_the_main_key_selects_the_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign(&mut app, "Q", &[Tool::Blur]);
    assign_further(&mut app, "B", Tool::Blur);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Move;
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    let brushes = Tool::ALL.into_iter().filter(|t| t.key() == 'B').count();
    let mut seen = Vec::new();
    for _ in 0..=brushes {
        tap(&mut h, Key::B, Modifiers::SHIFT);
        seen.push(h.state().ui.tool);
    }
    assert!(seen.contains(&Tool::Blur), "Shift+B reaches Blur: {seen:?}");
    assert_eq!(seen.last(), Some(&Tool::Brush), "and wraps: {seen:?}");
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Blur);
}

/// Blur shares B with the brushes and has Q for itself: Q selects Blur, not the group's last tool (#21295).
#[test]
fn a_further_key_of_its_own_selects_the_tool_that_shares_its_main_letter() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign(&mut app, "B", &[Tool::Blur]);
    assign_further(&mut app, "Q", Tool::Blur);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Move;
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Blur);
}

/// The dialog marks the toolbar's Hand Tool as alone on H, although the workspaces' hand tools have H too, and a
/// workspace's tools do not join the toolbar's group (#21295).
#[test]
fn the_toolbars_shared_group_leaves_the_workspace_tools_out() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let keymap = crate::prefs_ui::shortcuts::draft_keymap(&app);
    let kind = |id: &str| keymap.catalog().iter().find(|row| row.command.id == id).map(|row| row.kind.clone());
    assert_eq!(kind("tools.select.brush"), kind("tools.select.blur"));
    assert!(kind("selectMask.hand").is_some());
    assert_ne!(kind("tools.select.hand"), kind("selectMask.hand"));
}

/// K as a further key of Move, whose main key is V: K picks within Move and Frame, not within V's tools (#21295).
#[test]
fn a_further_key_picks_within_its_own_letters_group() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assign_further(&mut app, "K", Tool::Move);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Move;
    tap(&mut h, Key::K, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::Frame);
    tap(&mut h, Key::B, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    tap(&mut h, Key::K, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Frame, "K comes back to its group's last tool");
    tap(&mut h, Key::K, Modifiers::SHIFT);
    assert_eq!(h.state().ui.tool, Tool::Move);
}

/// Q is a further key of Blur and Sharpen and no tool's main key: Q picks within the two, whatever their main keys, and
/// Blur's own main key N still selects Blur (#21295).
#[test]
fn a_letter_tools_have_only_as_a_further_key_picks_within_them() {
    for shift_switch in [true, false] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
        app.run("prefs.set", json!({"path": format!("shortcuts.{}", crate::tool_shortcuts::PREVIEW_MODE), "value": ""})).unwrap();
        assign(&mut app, "N", &[Tool::Blur]);
        assign_further(&mut app, "Q", Tool::Blur);
        assign_further(&mut app, "Q", Tool::Sharpen);
        app.session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        let mut h = app_harness(app);
        h.state_mut().ui.tool = Tool::Move;
        tap(&mut h, Key::Q, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Blur);
        tap(&mut h, Key::Q, if shift_switch { Modifiers::SHIFT } else { Modifiers::NONE });
        assert_eq!(h.state().ui.tool, Tool::Sharpen);
        tap(&mut h, Key::V, Modifiers::NONE);
        tap(&mut h, Key::Q, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Sharpen, "Q comes back to its group's last tool");
        tap(&mut h, Key::N, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Blur);
    }
}

/// Blur and Sharpen share N, and Blur has F10 for itself: F10 selects Blur, whichever of the two is active or was last,
/// also where the plain letter cycles (#21295).
#[test]
fn a_further_key_that_is_no_letter_selects_just_its_tool() {
    for shift_switch in [true, false] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("prefs.set", json!({"path": format!("shortcuts.{}", crate::tool_shortcuts::PREVIEW_MODE), "value": ""})).unwrap();
        assign(&mut app, "N", &[Tool::Blur, Tool::Sharpen]);
        // An imported shortcut set brings such a key; typed in the dialog, a tool's key must be a letter.
        let alternates = json!({crate::tool_shortcuts::id(Tool::Blur): ["F10"]});
        app.run("edit.keyboardShortcuts", json!({"alternates": alternates, "checkMenuKeys": false})).unwrap();
        app.session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift_switch);
        let mut h = app_harness(app);
        h.state_mut().ui.tool = Tool::Blur;
        for _ in 0..2 {
            tap(&mut h, Key::F10, Modifiers::NONE);
            assert_eq!(h.state().ui.tool, Tool::Blur);
        }
        tap(&mut h, Key::N, if shift_switch { Modifiers::SHIFT } else { Modifiers::NONE });
        assert_eq!(h.state().ui.tool, Tool::Sharpen);
        tap(&mut h, Key::V, Modifiers::NONE);
        tap(&mut h, Key::F10, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Blur);
    }
}

/// N as Blur's further key, with Toggle Preview Mode still on its default N: N selects Blur, whether N is Blur's only
/// key or comes after a main one (#21295).
#[test]
fn a_further_letter_wins_over_another_commands_default() {
    for main in [None, Some("X")] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        if let Some(main) = main {
            app.run("edit.keyboardShortcuts", json!({"set": {crate::tool_shortcuts::id(Tool::Blur): main}})).unwrap();
        }
        assign_further(&mut app, "N", Tool::Blur);
        let mut h = app_harness(app);
        h.state_mut().ui.tool = Tool::Move;
        tap(&mut h, Key::N, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, Tool::Blur, "main key {main:?}");
    }
}

/// K is Frame's own letter and Move's further key: without the Shift preference the plain K steps between them (#21295).
#[test]
fn a_further_key_cycles_with_the_one_tool_that_has_it_as_its_main_letter() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assign_further(&mut app, "K", Tool::Move);
    app.session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = false);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Frame;
    for want in [Tool::Move, Tool::Frame] {
        tap(&mut h, Key::K, Modifiers::NONE);
        assert_eq!(h.state().ui.tool, want);
    }
}

/// A tool whose only key is a further letter keeps it on its own command, whose key the tool's card shows (#21295).
#[test]
fn a_tools_only_letter_stays_on_its_command() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assign_further(&mut app, "N", Tool::Blur);
    let rows = crate::shortcut_dispatch::command_rows(&app);
    let overrides = crate::shortcut_dispatch::overrides(&app, &rows);
    let command = craft::ui::runtime::commands::CommandRef::from(crate::panels::tool_commands::command_of(Tool::Blur));
    assert_eq!(overrides.get(&command.key()), Some(&["N".to_owned()][..]));
}

/// Q is a further key only of the lassos: a held Q switches for the hold and springs back on release (#21295).
#[test]
fn a_held_letter_tools_have_only_as_a_further_key_springs_back() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign_further(&mut app, "Q", Tool::Lasso);
    assign_further(&mut app, "Q", Tool::PolygonLasso);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    let q = |pressed| egui::Event::Key { key: Key::Q, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.event(q(true));
    h.run_steps(30);
    assert_eq!(h.state().ui.tool, Tool::Lasso);
    h.event(q(false));
    h.run_steps(4);
    assert_eq!(h.state().ui.tool, Tool::Brush);
    assert_eq!(h.state().ui.spring, None);
}

/// Brush keeps B with its group and has Q for itself: Q selects Brush also when B's last tool is another (#21295).
#[test]
fn a_further_key_of_the_groups_first_tool_selects_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    assign_further(&mut app, "Q", Tool::Brush);
    let mut h = app_harness(app);
    h.state_mut().ui.tool = Tool::Brush;
    tap(&mut h, Key::B, Modifiers::SHIFT);
    assert_ne!(h.state().ui.tool, Tool::Brush);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}
