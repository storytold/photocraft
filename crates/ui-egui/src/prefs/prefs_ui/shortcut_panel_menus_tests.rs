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

#[test]
fn assigned_layers_command_runs_from_the_keyboard() {
    use super::shortcut_capture_tests::tap;
    use craft::layers::ui::panel::LayersPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    use egui::{Key, Modifiers};

    let mut h = harness();
    let ctx = h.ctx.clone();
    let command = CommandRef::from(LayersPanelCommands::ShowFilters);
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("Panel Menus");
    h.run_steps(3);
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("editor");
    let row = session.keymap.catalog().iter().find(|row| row.command == command).expect("Layers command");
    assert_eq!(category_of(row), PANEL_AREA);
    let catalog = crate::shortcut_dispatch::command_rows(h.state());
    assert!(catalog.iter().any(|row| row.command == command), "runtime catalog retains the command");
    assert!(!crate::shortcut_dispatch::bridged_rows(h.state()).iter().any(|row| row.command == command));
    rebind(h.state_mut(), &command, Binding::parse("F12").expect("binding"), Policy::Steal).expect("assign");
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    let before = h.state().ui.layers_settings.show_filters;
    tap(&mut h, Key::F12, Modifiers::NONE);
    assert_ne!(h.state().ui.layers_settings.show_filters, before);
}

#[test]
fn rendered_panel_headings_are_alphabetical() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("Panel Menus");
    // Keep the full Panel Menus list mounted while checking heading positions.
    h.run_steps(3);
    let roster = crate::panels::panel_docking::shortcut_panel_rows(h.state());
    // The app also exposes headings from the docked panels behind the dialog.
    // Identify the common ancestor of two shortcut-table headings, then read
    // only its descendants in screen order.
    let nodes: Vec<_> = h
        .query_all_by_role(Role::Heading)
        .filter_map(|node| {
            let label = node.accesskit_node().label()?.to_string();
            roster.iter().any(|(panel, _, _)| panel == &label).then_some((node, label))
        })
        .collect();
    let find_heading = |name: &str| nodes.iter().rev().find(|(_, label)| label == name).expect("table heading").0;
    let ancestors = |node: egui_kittest::Node<'_>| std::iter::successors(node.parent(), |n| n.parent()).map(|n| n.accesskit_node().id()).collect::<Vec<_>>();
    let other = ancestors(find_heading("Channels"));
    let table = ancestors(find_heading("Actions")).into_iter().find(|id| other.contains(id)).expect("shared table");
    let mut headings: Vec<_> =
        nodes.into_iter().filter(|(node, _)| ancestors(*node).contains(&table)).map(|(node, label)| (node.rect().top(), label)).collect();
    headings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let headings: Vec<_> = headings.into_iter().map(|(_, label)| label).collect();
    assert!(headings.len() >= 2, "multiple panel headings are visible: {headings:?}");
    assert!(headings.windows(2).all(|pair| pair[0] <= pair[1]), "{headings:?}");
}
