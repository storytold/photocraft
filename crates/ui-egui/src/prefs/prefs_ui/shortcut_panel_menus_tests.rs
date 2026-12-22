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
fn both_recording_commands_are_listed_when_idle_and_recording() {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::{CommandRef, CommandState};

    let mut h = harness();
    h.state_mut().run("file.new", serde_json::json!({"width": 8, "height": 8})).expect("new document");
    let start = CommandRef::from(ActionsPanelCommands::StartRecording);
    let stop = CommandRef::from(ActionsPanelCommands::StopRecording);
    let check = |app: &crate::PhotocraftApp, recording: bool| {
        let keymap = super::shortcuts::dialog_keymap(app);
        let states = crate::actions::menu::states(app);
        let language = crate::i18n::Lang::from_pref(&app.session.prefs().interface.language);
        for (command, enabled, label) in [(&start, !recording, "Start Recording"), (&stop, recording, "Stop Recording")] {
            let row = keymap.catalog().iter().find(|row| &row.command == command).expect("recording command");
            assert_eq!(category_of(row), PANEL_AREA);
            assert_eq!(row.label, crate::i18n::tr(language, label));
            let state = states.iter().find(|(id, _)| id == command).expect("recording command state");
            assert_eq!(state.1, CommandState::new().enabled(enabled));
        }
    };
    check(h.state(), false);
    h.state_mut().run("actions.record", serde_json::json!({"name": "Recording trial"})).expect("start recording");
    h.run_steps(2);
    assert!(h.state().session.recording.target.is_some());
    check(h.state(), true);
}

#[test]
fn panel_shortcuts_follow_the_language_change_with_a_warm_catalog() {
    use crate::i18n::{Lang, with_language};
    use crate::panels::{layers_tree::MASK_OPTIONS, registry};

    let mut session = photocraft_engine::Session::new();
    session.prefs.edit(|prefs| prefs.interface.language = "en".into());
    let mut h = super::shortcut_capture_tests::harness_with(session);
    h.run_steps(2);
    let english = super::shortcuts::dialog_keymap(h.state());
    let english_mask = english.catalog().iter().find(|row| row.command.id == MASK_OPTIONS).expect("Mask Options command");
    assert_eq!(english_mask.label, "Mask Options…");
    if !crate::i18n::needs_catalogs() {
        return;
    }

    let lang = Lang::from_code("de").expect("German");
    let properties = registry::entry("properties").expect("Properties panel");
    let translated_title = with_language(lang, properties.label);
    assert_ne!(translated_title, "Properties", "the fixture must change the panel heading");
    h.state_mut().session.prefs.edit(|prefs| prefs.interface.language = lang.code().into());
    h.run_steps(2);
    let german = super::shortcuts::dialog_keymap(h.state());
    let mask = german.catalog().iter().find(|row| row.command.id == MASK_OPTIONS).expect("Mask Options command");
    assert_eq!(category_of(mask), PANEL_AREA);
    assert_eq!(mask.paths[0][0], translated_title);
    assert_eq!(mask.label, with_language(lang, || tl!("Mask Options…")));
}

#[test]
fn a_recorded_action_named_panel_menus_stays_in_application_menus() {
    use photocraft_engine::actions_cmds::ActionsExt as _;

    let mut h = harness();
    h.state_mut().session.actions_mut().list.new_action("Panel Menus", None).expect("named action");
    h.run_steps(2);
    let keymap = super::shortcuts::dialog_keymap(h.state());
    let list = h.state().session.actions().list.actions();
    let id = crate::actions::shortcut_id(list, list.len() - 1).expect("function-key id of the named action");
    let action = keymap.catalog().iter().find(|row| row.command.id == id).expect("named action row");
    assert_eq!(category_of(action), MENU_AREA);
}

#[test]
fn rendered_panel_headings_are_alphabetical() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use std::collections::BTreeSet;

    let mut session = photocraft_engine::Session::new();
    session.prefs.edit(|p| p.interface.language = "en".into());
    let mut h = super::shortcut_capture_tests::harness_with(session);
    let ctx = h.ctx.clone();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    set_area(h.state_mut(), &ctx, PANEL_AREA).expect("Panel Menus");
    h.run_steps(3);

    // Check the complete catalog's first-seen groups independently of the
    // mounted table. The table groups in catalog order.
    let catalog = h.state().prefs_rt.shortcuts.as_ref().expect("editor").keymap.catalog();
    let panels: Vec<_> = catalog.iter().filter(|row| category_of(row) == PANEL_AREA).collect();
    let mut expected = BTreeSet::new();
    let groups: Vec<_> = panels.iter().filter_map(|row| row.paths.first()?.first()).filter(|title| expected.insert((*title).clone())).cloned().collect();
    assert!(expected.contains("Layers") && expected.contains("Properties"));
    assert_eq!(groups, expected.iter().cloned().collect::<Vec<_>>(), "catalog group order");
    // At half a viewport per step, even a one-row viewport needs at most
    // twice the number of panel rows, plus their headers and settling frames.
    let step_limit = 2 * (panels.len() + expected.len()) + 8;

    let mut seen = BTreeSet::new();
    let mut headings = Vec::new();
    let mut previous = None;
    let mut unchanged = 0;
    for step in 0..step_limit {
        let dialogs: Vec<_> =
            h.query_all_by_role(Role::Dialog).filter(|node| node.accesskit_node().label().as_deref() == Some("Keyboard Shortcuts and Menus")).collect();
        assert_eq!(dialogs.len(), 1, "one shortcut dialog");
        let dialog = dialogs[0].accesskit_node().id();
        let in_dialog = |node: egui_kittest::Node<'_>| std::iter::successors(node.parent(), |n| n.parent()).any(|n| n.accesskit_node().id() == dialog);
        let tables: Vec<_> = h.query_all_by_role(Role::Table).filter(|node| in_dialog(*node)).collect();
        assert_eq!(tables.len(), 1, "one shortcut table");
        let table = tables[0].accesskit_node().id();
        let viewport = tables[0].rect();
        let in_table = |node: egui_kittest::Node<'_>| std::iter::successors(node.parent(), |n| n.parent()).any(|n| n.accesskit_node().id() == table);
        // The dialog's History heading is outside the table. The actual
        // History group, when present, is included here.
        let mut visible: Vec<_> = h
            .query_all_by_role(Role::Heading)
            .filter(|node| in_table(*node))
            .filter_map(|node| Some((node.rect().top(), node.accesskit_node().label()?.to_string())))
            .collect();
        visible.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, label) in visible {
            assert!(expected.contains(&label), "unexpected table heading {label}");
            if seen.insert(label.clone()) {
                headings.push(label);
            }
        }
        if seen == expected {
            assert_eq!(headings, groups, "rendered heading order");
            return;
        }
        // Row identities and positions change while scrolling even inside a
        // long group without a heading. Stop if the table reaches its end.
        let mut rows: Vec<_> =
            h.query_all_by_role(Role::Row).filter(|node| in_table(*node)).map(|node| (node.accesskit_node().id(), node.rect().top().to_bits())).collect();
        rows.sort_by_key(|row| row.0);
        let progress = (rows, seen.len());
        unchanged = if previous.as_ref() == Some(&progress) { unchanged + 1 } else { 0 };
        assert!(unchanged < 3, "table stopped at step {step}; missing {:?}, observed {headings:?}", expected.difference(&seen).collect::<Vec<_>>());
        previous = Some(progress);
        h.hover_at(viewport.center());
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -viewport.height() * 0.5),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(2);
    }
    panic!("table exceeded {step_limit} steps; missing {:?}", expected.difference(&seen).collect::<Vec<_>>());
}
