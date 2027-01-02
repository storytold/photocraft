//! #25596: the Properties panel menu of a Channel Mixer adjustment layer lists Auto-Select Parameter, Save / Load
//! Channel Mixer Preset, Delete Current Preset and Reset Channel Mixer in that order and those groups before Close and
//! Close Tab Group. Reset Channel Mixer is greyed at Default and otherwise restores Default (identity mix, Constant 0,
//! Monochrome off) while keeping the selected Output Channel and merging into the "Modify Channel Mixer Layer" history
//! state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::{PropertiesCommand, auto_select};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

fn cmd(command: PropertiesCommand) -> CommandRef {
    CommandRef::from(command)
}

/// A small RGB document with a Channel Mixer adjustment layer on top, its settings (not its mask) shown in Properties.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.newAdjustmentLayer.channelMixer", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.ui.mask_target = false;
    (app, layer)
}

fn rows(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app)
        .iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id.to_string()),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect()
}

fn state(app: &PhotocraftApp, command: PropertiesCommand) -> CommandState {
    let target = cmd(command);
    let panel = registry::entry("properties").unwrap();
    let states = (panel.states)(app, panel.id);
    states.iter().find(|(c, _)| *c == target).map(|(_, s)| s.clone()).expect("the row has a state")
}

fn fire(app: &mut PhotocraftApp, command: PropertiesCommand) {
    let ctx = app.ctx().clone();
    let target = cmd(command);
    assert!(registry::run_fired(app, &ctx, &target), "{} belongs to the Properties panel", target.id);
}

fn mixer(app: &PhotocraftApp, layer: LayerId) -> Adjustment {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(adj @ Adjustment::ChannelMixer { .. }) => adj.clone(),
        other => panic!("expected Channel Mixer, got {other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn a_channel_mixer_layer_lists_its_entries_in_order_with_greying_and_hints() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    let expected = [
        Some(cmd(PropertiesCommand::AutoSelectParameter).id),
        None,
        Some(cmd(PropertiesCommand::SaveChannelMixerPreset).id),
        Some(cmd(PropertiesCommand::LoadChannelMixerPreset).id),
        Some(cmd(PropertiesCommand::DeleteChannelMixerPreset).id),
        None,
        Some(cmd(PropertiesCommand::ResetChannelMixer).id),
    ];
    assert_eq!(rows(&app), expected, "exact order and separator groups");

    assert_eq!(
        state(&app, PropertiesCommand::AutoSelectParameter),
        CommandState::new().enabled(false).checked(false).title("Auto-Select Parameter").hint("Not yet supported for Channel Mixer layers.")
    );
    assert_eq!(
        state(&app, PropertiesCommand::SaveChannelMixerPreset),
        CommandState::new().enabled(false).title("Save Channel Mixer Preset…").hint("Channel Mixer preset files are not yet supported.")
    );
    assert_eq!(
        state(&app, PropertiesCommand::LoadChannelMixerPreset),
        CommandState::new().enabled(false).title("Load Channel Mixer Preset…").hint("Channel Mixer preset files are not yet supported.")
    );
    assert_eq!(
        state(&app, PropertiesCommand::DeleteChannelMixerPreset),
        CommandState::new().enabled(false).title("Delete Current Preset").hint("No user Channel Mixer preset is selected.")
    );
    assert_eq!(state(&app, PropertiesCommand::ResetChannelMixer), CommandState::new().enabled(false).title("Reset Channel Mixer"));

    // Firing any disabled row changes nothing, records no history, and does not toggle Auto-Select Parameter. A
    // placeholder says why in the status bar, and a control-channel call is refused with the same reason.
    let before_history = history(&app);
    let before_auto = auto_select(app.ctx());
    let ctx = app.ctx().clone();
    for (placeholder, hint) in [
        (PropertiesCommand::AutoSelectParameter, "Not yet supported for Channel Mixer layers."),
        (PropertiesCommand::SaveChannelMixerPreset, "Channel Mixer preset files are not yet supported."),
        (PropertiesCommand::LoadChannelMixerPreset, "Channel Mixer preset files are not yet supported."),
        (PropertiesCommand::DeleteChannelMixerPreset, "No user Channel Mixer preset is selected."),
    ] {
        app.ui.status.clear();
        app.ui.status_error = false;
        fire(&mut app, placeholder);
        assert_eq!(app.ui.status, hint);
        assert!(app.ui.status_error);
        let refused = crate::menus::invoke(&mut app, &ctx, &cmd(placeholder).id, json!({}));
        assert!(refused.is_err_and(|error| error.contains(hint)), "{placeholder:?} is refused with its reason, not reported as success");
    }
    app.ui.status.clear();
    app.ui.status_error = false;
    fire(&mut app, PropertiesCommand::ResetChannelMixer);
    assert_eq!(history(&app), before_history);
    assert_eq!(auto_select(app.ctx()), before_auto);
    assert!(app.ui.status.is_empty(), "{}", app.ui.status);

    // After any edit (Custom): Reset Channel Mixer lights up while Delete Current Preset stays greyed.
    app.run("layer.setAdjustment", json!({"layer": layer.0, "red": [80, 20, 0, 5]})).unwrap();
    assert!(state(&app, PropertiesCommand::ResetChannelMixer).is_enabled());
    assert!(!state(&app, PropertiesCommand::DeleteChannelMixerPreset).is_enabled(), "greyed at Custom too");
}

#[test]
fn reset_channel_mixer_restores_default_keeps_output_channel_and_merges_modify_history() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    let default = mixer(&app, layer);

    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);

    // Switch Output Channel from Red to Green in the Properties editor.
    let output_combo = h.get_by_role_and_label(Role::ComboBox, "Output Channel");
    output_combo.click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, "Green").click();
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Output Channel").accesskit_node().value().as_deref(), Some("Green"));

    // Edit the Green channel + Constant with the Properties session's coalescing key (as a Properties edit does).
    let key = crate::adjust_editors::layer_key(h.state(), layer, "channelMixer");
    h.state_mut().run("layer.setAdjustment", json!({"layer": layer.0, "green": [10, 80, 10, 15], "coalesce": key})).unwrap();
    h.run_steps(4);
    assert_ne!(mixer(h.state(), layer), default);
    assert!(state(h.state(), PropertiesCommand::ResetChannelMixer).is_enabled());

    let steps_after_edit = history(h.state());
    assert_eq!(steps_after_edit.last().map(String::as_str), Some("Modify Channel Mixer Layer"));

    // Reset Channel Mixer restores Default (identity mix, Constant 0, Monochrome off), keeps Output Channel = Green,
    // and merges into the existing "Modify Channel Mixer Layer" history state.
    fire(h.state_mut(), PropertiesCommand::ResetChannelMixer);
    h.run_steps(4);

    assert_eq!(mixer(h.state(), layer), default, "identity mix, Constant 0, Monochrome off");
    assert!(!state(h.state(), PropertiesCommand::ResetChannelMixer).is_enabled(), "greyed again at Default");
    let steps_after_reset = history(h.state());
    assert_eq!(steps_after_reset.len(), steps_after_edit.len(), "merged into the Modify Channel Mixer Layer state: {steps_after_reset:?}");
    assert_eq!(steps_after_reset.last().map(String::as_str), Some("Modify Channel Mixer Layer"));
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Output Channel").accesskit_node().value().as_deref(),
        Some("Green"),
        "selected Output Channel is kept after Reset"
    );

    // Turning Monochrome on also enables Reset Channel Mixer, which turns Monochrome back off and restores Default.
    h.state_mut().run("layer.setAdjustment", json!({"layer": layer.0, "monochrome": true, "gray": [50, 30, 20, 10]})).unwrap();
    h.run_steps(2);
    assert!(state(h.state(), PropertiesCommand::ResetChannelMixer).is_enabled());
    fire(h.state_mut(), PropertiesCommand::ResetChannelMixer);
    assert_eq!(mixer(h.state(), layer), default, "Monochrome turned off and Default restored");
    assert!(!state(h.state(), PropertiesCommand::ResetChannelMixer).is_enabled());
}

#[test]
fn mask_tab_and_sibling_layers_keep_their_own_menus_and_shortcuts_list_channel_mixer_rows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    let background = app.session.active().unwrap().doc.layers.first().unwrap().id;

    // Mask-tab precedence: targeting the mask shows the mask rows, not the Channel Mixer rows.
    if app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = rows(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())));
    assert!(!masked.contains(&Some(cmd(PropertiesCommand::ResetChannelMixer).id)));

    // Pixel layer and Brightness/Contrast keep the dock's rows alone; Posterize keeps its own rows.
    app.ui.mask_target = false;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    assert!(rows(&app).is_empty());
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    assert!(rows(&app).is_empty());
    app.run("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(rows(&app), [Some(cmd(PropertiesCommand::AutoSelectParameter).id), None, Some(cmd(PropertiesCommand::ResetPosterize).id)]);

    // Keyboard Shortcuts lists all Channel Mixer flyout commands under Properties even without a Channel Mixer active.
    let listed = panel_docking::shortcut_panel_rows(&app);
    for (command, expected_label) in [
        (PropertiesCommand::SaveChannelMixerPreset, "Save Channel Mixer Preset…"),
        (PropertiesCommand::LoadChannelMixerPreset, "Load Channel Mixer Preset…"),
        (PropertiesCommand::DeleteChannelMixerPreset, "Delete Current Preset"),
        (PropertiesCommand::ResetChannelMixer, "Reset Channel Mixer"),
    ] {
        let target = cmd(command);
        let (panel, label, _) = listed.iter().find(|(_, _, c)| *c == target).unwrap_or_else(|| panic!("missing {}", target.id));
        assert_eq!((panel.as_str(), label.as_str()), ("Properties", expected_label));
    }
}

#[test]
fn keyboard_opens_channel_mixer_menu_with_accessible_names_and_states() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    app.run("layer.setAdjustment", json!({"layer": layer.0, "blue": [0, 20, 80, 0]})).unwrap();

    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);

    // Focus the Panel Menu button and open it with Enter (keyboard only).
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    assert!(
        h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").is_focused(),
        "Panel Menu button receives keyboard focus"
    );
    h.event(Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(4);

    let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default().to_string();
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|node| label(&node) == "Close Tab Group"))
        .expect("Properties panel menu opens by keyboard");

    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let all_items: Vec<_> = popup.children_recursive().filter(|node| is_row(node.accesskit_node().role())).collect();
    let start = all_items.iter().position(|node| label(node) == "Auto-Select Parameter").expect("Auto-Select Parameter in menu");
    let items = &all_items[start..];
    let labels: Vec<String> = items.iter().map(label).collect();
    assert_eq!(
        labels,
        [
            "Auto-Select Parameter",
            "Save Channel Mixer Preset…",
            "Load Channel Mixer Preset…",
            "Delete Current Preset",
            "Reset Channel Mixer",
            "Close",
            "Close Tab Group",
        ]
    );

    // Verify roles, enabled states, and checked state via AccessKit.
    assert_eq!(items[0].accesskit_node().role(), Role::MenuItemCheckBox);
    assert_eq!(items[0].accesskit_node().toggled(), Some(Toggled::False));
    assert!(items[0].accesskit_node().is_disabled(), "Auto-Select Parameter disabled");
    assert!(items[1].accesskit_node().is_disabled(), "Save Channel Mixer Preset… disabled");
    assert!(items[2].accesskit_node().is_disabled(), "Load Channel Mixer Preset… disabled");
    assert!(items[3].accesskit_node().is_disabled(), "Delete Current Preset disabled");
    assert!(!items[4].accesskit_node().is_disabled(), "Reset Channel Mixer enabled after edit");
}
