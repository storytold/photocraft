//! Panel flyout commands in the mounted shortcut editor.
use super::shortcut_capture_tests::harness;
use super::shortcuts::{MENU_AREA, PANEL_AREA, category_of, press_ok, rebind, set_area};
use craft::keymap::{Binding, Policy};

#[test]
fn flyout_commands_move_to_panel_menus_and_can_be_rebound() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let flyout = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("select Panel Menus");
    h.run_steps(3);
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("open editor");
    let candidates: Vec<_> = session
        .keymap
        .catalog()
        .iter()
        .filter(|row| category_of(row) == PANEL_AREA && flyout.iter().any(|(_, _, cmd)| cmd.key() == row.command.key()))
        .collect();
    let row = candidates.iter().find(|row| row.command.key() != row.command.id).or_else(|| candidates.first()).expect("a panel command");
    assert_ne!(category_of(row), MENU_AREA);
    let command = row.command.clone();
    rebind(h.state_mut(), &command, Binding::parse("Ctrl+Shift+F12").expect("binding"), Policy::Steal).expect("rebind");
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    assert!(h.state().session.prefs().shortcuts.contains_key(&command.key()), "the panel binding is saved");
    let catalog = crate::shortcut_dispatch::command_rows(h.state());
    let overrides = crate::shortcut_dispatch::overrides(h.state(), &catalog);
    assert!(overrides.get(&command.key()).is_some(), "the runtime receives the same command key");
}

#[test]
fn every_flyout_identity_is_in_the_shortcut_catalog() {
    let h = harness();
    let flyout = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    let mut catalog = crate::shortcut_dispatch::command_rows(h.state());
    catalog.extend(crate::shortcut_dispatch::bridged_rows(h.state()));
    for (panel, label, command) in &flyout {
        let row = catalog.iter().find(|row| row.command.key() == command.key()).unwrap_or_else(|| panic!("missing {panel} / {label}: {}", command.key()));
        assert!(matches!(category_of(row), PANEL_AREA | super::shortcuts::TOOL_AREA), "{panel} / {label}");
    }
}

#[test]
fn parameterized_flyout_bindings_keep_their_identity() {
    let h = harness();
    let flyout = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    let catalog = crate::shortcut_dispatch::command_rows(h.state());
    for (_, _, command) in flyout.iter().filter(|(_, _, command)| command.key() != command.id) {
        let row = catalog.iter().find(|row| row.command.key() == command.key()).expect("parameterized command");
        assert_eq!(row.command.params, command.params);
    }
}

#[test]
fn fired_parameterized_command_invokes_with_its_parameters() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let value = !h.state().session.prefs().workspace.auto_show_hidden_panels;
    let command =
        craft::ui::runtime::commands::CommandRef::with_params("prefs.set", serde_json::json!({"path": "workspace.autoShowHiddenPanels", "value": value}));
    let fired = crate::blend_keys::test_fired(command);
    crate::shortcut_dispatch::run_fired(h.state_mut(), &ctx, &[fired]);
    assert_eq!(h.state().session.prefs().workspace.auto_show_hidden_panels, value);
}

#[test]
fn ordinary_dialog_lists_contextual_commands_under_alphabetical_panels() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("select Panel Menus");
    h.run_steps(3);
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("open editor");
    let rows = session.keymap.catalog();
    for (id, panel) in
        [(crate::panels::layers_tree::MASK_OPTIONS, "Properties"), ("layer.ungroupLayers", "Layers"), ("layer.new.layerFromBackground", "Layers")]
    {
        let row = rows.iter().find(|row| row.command.id == id).expect("contextual command");
        assert_eq!(category_of(row), PANEL_AREA);
        assert_eq!(row.paths.first().and_then(|path| path.first()).map(String::as_str), Some(panel));
    }
    let roster = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    let headings: Vec<_> = roster.iter().map(|(panel, _, _)| panel.as_str()).collect();
    assert!(headings.windows(2).all(|pair| pair[0] <= pair[1]), "panel headings are alphabetical");
}
