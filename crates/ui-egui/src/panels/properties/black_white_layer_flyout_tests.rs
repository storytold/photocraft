//! #25564: the Properties panel menu of a Black & White adjustment layer lists Auto-Select Parameter, Auto-Select
//! Targeted Adjustment Tool, a separator, Save / Load Black & White Preset…, Delete Current Preset, a separator, and
//! Reset Black & White before the dock's Close and Close Tab Group.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::PropertiesCommand;
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

fn cmd(c: PropertiesCommand) -> String {
    CommandRef::from(c).id
}

/// A small RGB document with a Black & White adjustment layer on top, its settings (not its mask) shown in Properties.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.newAdjustmentLayer.blackWhite", json!({})).unwrap();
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

fn state(app: &PhotocraftApp, id: &str) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    let states = (panel.states)(app, panel.id);
    states.iter().find(|(command, _)| command.id == id).map(|(_, state)| state.clone()).expect("the row has a state")
}

fn fire(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, &CommandRef::new(id)), "{id} belongs to the Properties panel");
}

fn black_white(app: &PhotocraftApp, layer: LayerId) -> ([f32; 6], Option<[f32; 3]>) {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::BlackWhite { weights, tint }) => (*weights, *tint),
        other => panic!("expected Black & White layer, got {other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn black_white_layer_lists_expected_rows_separators_and_disabled_hints() {
    let (mut app, layer) = app();
    let expected = [
        Some(cmd(PropertiesCommand::AutoSelectParameter)),
        Some(cmd(PropertiesCommand::AutoSelectTargetedAdjustmentTool)),
        None,
        Some(cmd(PropertiesCommand::SaveBlackWhitePreset)),
        Some(cmd(PropertiesCommand::LoadBlackWhitePreset)),
        Some(cmd(PropertiesCommand::DeleteBlackWhitePreset)),
        None,
        Some(cmd(PropertiesCommand::ResetBlackWhite)),
    ];
    assert_eq!(rows(&app), expected, "rows and separators match the reference order");

    let expected_disabled = |label: &'static str, hint: &'static str, checked: Option<bool>| {
        let mut st = CommandState::new().enabled(false).title(crate::i18n::t(label)).hint(crate::i18n::t(hint).to_string());
        if let Some(c) = checked {
            st = st.checked(c);
        }
        st
    };
    for (command, label, hint, checked) in [
        (PropertiesCommand::AutoSelectParameter, "Auto-Select Parameter", "Not available for Black & White layers yet.", Some(false)),
        (
            PropertiesCommand::AutoSelectTargetedAdjustmentTool,
            "Auto-Select Targeted Adjustment Tool",
            "Not available for Black & White layers yet.",
            Some(false),
        ),
        (PropertiesCommand::SaveBlackWhitePreset, "Save Black & White Preset…", "Saving Black & White presets is not available yet.", None),
        (PropertiesCommand::LoadBlackWhitePreset, "Load Black & White Preset…", "Loading Black & White presets is not available yet.", None),
        (PropertiesCommand::DeleteBlackWhitePreset, "Delete Current Preset", "Built-in and custom presets cannot be deleted.", None),
    ] {
        assert_eq!(state(&app, &cmd(command)), expected_disabled(label, hint, checked), "{label} disabled state and translated hint");
    }

    assert_eq!(
        state(&app, &cmd(PropertiesCommand::ResetBlackWhite)),
        CommandState::new().enabled(false).title(crate::i18n::t("Reset Black & White")),
        "Reset Black & White is greyed at defaults"
    );

    // Firing a row that has no behaviour yet changes nothing, adds no history, does not toggle Auto-Select Parameter,
    // and says so in the status bar and to automation instead of reporting success.
    let before = history(&app);
    for (command, hint) in [
        (PropertiesCommand::AutoSelectParameter, "Not available for Black & White layers yet."),
        (PropertiesCommand::AutoSelectTargetedAdjustmentTool, "Not available for Black & White layers yet."),
        (PropertiesCommand::SaveBlackWhitePreset, "Saving Black & White presets is not available yet."),
        (PropertiesCommand::LoadBlackWhitePreset, "Loading Black & White presets is not available yet."),
        (PropertiesCommand::DeleteBlackWhitePreset, "Built-in and custom presets cannot be deleted."),
    ] {
        app.ui.status.clear();
        app.ui.status_error = false;
        fire(&mut app, &cmd(command));
        assert_eq!((app.ui.status.as_str(), app.ui.status_error), (crate::i18n::t(hint), true), "{hint}");
        let ctx = app.ctx().clone();
        let refused = crate::menus::invoke::invoke_typed(&mut app, &ctx, &cmd(command), json!({}));
        assert!(
            matches!(&refused, Err(photocraft_engine::EngineError::Automation { code: photocraft_engine::error::AutomationErrorCode::CommandDisabled, message }) if message == crate::i18n::t(hint)),
            "{hint}: {refused:?}"
        );
    }
    app.ui.status.clear();
    app.ui.status_error = false;
    fire(&mut app, &cmd(PropertiesCommand::ResetBlackWhite));
    assert_eq!(history(&app), before);
    assert!(!super::adjustments::auto_select(app.ctx()), "Auto-Select Parameter stays off when fired on Black & White");
    assert!(app.ui.status.is_empty(), "{}", app.ui.status);

    // Mask-tab precedence: targeting the pixel mask shows mask rows instead of Black & White rows.
    if app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = rows(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "mask rows stay on mask tab: {masked:?}");
    assert!(!masked.contains(&Some(cmd(PropertiesCommand::ResetBlackWhite))), "Black & White rows are hidden on mask tab: {masked:?}");

    // Sibling adjustment layers and non-adjustment layers stay unchanged.
    app.ui.mask_target = false;
    app.run("layer.newAdjustmentLayer.threshold", json!({})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(
        rows(&app),
        [Some(cmd(PropertiesCommand::AutoSelectParameter)), None, Some(cmd(PropertiesCommand::ResetThreshold))],
        "Threshold keeps its own rows"
    );
    assert!(state(&app, &cmd(PropertiesCommand::AutoSelectParameter)).is_enabled(), "Auto-Select Parameter stays enabled on sibling layers");

    // Turned on there, the setting shows on the Black & White layer's row too, which stays greyed.
    fire(&mut app, &cmd(PropertiesCommand::AutoSelectParameter));
    assert!(super::adjustments::auto_select(app.ctx()));
    app.run("layer.select", json!({"layer": layer.0})).unwrap();
    app.ui.mask_target = false;
    let auto_row = state(&app, &cmd(PropertiesCommand::AutoSelectParameter));
    assert_eq!((auto_row.is_enabled(), auto_row.is_checked()), (false, Some(true)), "Auto-Select Parameter shows the saved value on Black & White");
    let threshold = app.session.active().unwrap().doc.layers.iter().find(|l| l.id != layer && matches!(l.content, LayerContent::Adjustment(_))).unwrap().id;
    app.run("layer.select", json!({"layer": threshold.0})).unwrap();
    app.ui.mask_target = false;
    fire(&mut app, &cmd(PropertiesCommand::AutoSelectParameter));
    assert!(!super::adjustments::auto_select(app.ctx()));

    let background = app.session.active().unwrap().doc.layers.first().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    assert!(rows(&app).is_empty(), "a Background layer keeps only the dock rows");
}

#[test]
fn reset_black_white_restores_defaults_clears_custom_and_preserves_found_in_one_history_step() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    // Open the panel on a non-default layer so PreviousState::found records the opening settings.
    app.run("layer.setAdjustment", json!({"layer": layer.0, "reds": 120, "blues": -10, "tint": true, "tintColor": "#336699"})).unwrap();
    let opened = app.session.active().unwrap().doc.layer(layer).unwrap().content.clone();
    let doc_id = app.session.active().unwrap().doc.id;

    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);

    // Manually edit Reds in the Properties panel so the Preset selector marks Custom.
    h.get_by_role_and_label(Role::SpinButton, "Reds").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("95".to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Custom"), "manual edit marks Preset Custom");
    assert!(!state(h.state(), &cmd(PropertiesCommand::DeleteBlackWhitePreset)).is_enabled(), "Delete Current Preset stays greyed on Custom");
    assert!(state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled(), "Reset Black & White lights up after edits");

    let edited = black_white(h.state(), layer);
    let before = history(h.state());
    fire(h.state_mut(), &cmd(PropertiesCommand::ResetBlackWhite));
    h.run_steps(4);

    let (weights, tint) = black_white(h.state(), layer);
    assert_eq!(weights, [40.0, 60.0, 40.0, 60.0, 20.0, 80.0], "default weights restored");
    assert_eq!(tint, None, "Tint is turned off");
    let params = photocraft_engine::adjust_params::to_params(&Adjustment::BlackWhite { weights, tint });
    assert_eq!(params["tintColor"], json!("#e1d3b3"), "default tint colour is (225, 211, 179)");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Default"), "Reset clears the Custom preset mark");
    assert!(!state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled(), "Reset Black & White is greyed again at defaults");

    let after = history(h.state());
    assert_eq!(after.len(), before.len() + 1, "one new history state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Black & White Layer"));

    // PreviousState::found still holds the settings from when the panel opened the layer.
    let found = crate::panels::adjustment_bottom_row::found(h.state(), doc_id, layer).cloned();
    assert!(matches!(opened, LayerContent::Adjustment(ref adj) if found.as_ref() == Some(adj)), "PreviousState::found is preserved after menu Reset");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(black_white(h.state(), layer), edited, "one Undo restores the pre-reset settings");
}

/// Starts the harness on a Black & White layer whose Reds the test types to `reds`, so its Preset shows Custom.
fn type_reds(h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, reds: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Reds").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(reds.to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn automation_is_refused_a_reset_the_comparison_with_the_original_holds_back() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    app.run("layer.setAdjustment", json!({"layer": layer.0, "reds": 120})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, crate::canvas::compare_split::COMMAND, json!({})).unwrap();
    assert!(crate::canvas::compare_split::on(&app));
    let edited = black_white(&app, layer);
    let before = history(&app);

    let refused = crate::menus::invoke::invoke_typed(&mut app, &ctx, &cmd(PropertiesCommand::ResetBlackWhite), json!({}));
    assert!(
        matches!(&refused, Err(photocraft_engine::EngineError::Automation { code: photocraft_engine::error::AutomationErrorCode::CommandDisabled, .. })),
        "{refused:?}"
    );
    assert_eq!((black_white(&app, layer), history(&app)), (edited, before), "the layer is as it was");
}

/// Whether `layer`'s Properties editor holds a Custom mark of the layer's current value.
fn has_custom(app: &PhotocraftApp, layer: LayerId) -> bool {
    let doc = app.session.active().unwrap().doc.id;
    let LayerContent::Adjustment(adj) = &app.session.active().unwrap().doc.layer(layer).unwrap().content else { panic!("not an adjustment layer") };
    let value = crate::adjust_editors::black_white_value(app, adj).expect("a Black & White value");
    crate::adjust_editors::black_white_presets::has_custom(app.ctx(), doc, layer, value)
}

#[test]
fn reset_black_white_stays_greyed_after_undoing_a_manual_edit_and_returns_on_redo() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    h.run_steps(4);
    type_reds(&mut h, "95");
    assert!(state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled());

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(black_white(h.state(), layer).0, [40.0, 60.0, 40.0, 60.0, 20.0, 80.0], "back at the defaults");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Default"));
    assert!(!has_custom(h.state(), layer), "the stale mark is not of the layer's value");
    assert!(!state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled(), "nothing to reset after Undo");

    h.state_mut().run("edit.redo", json!({})).unwrap();
    h.run_steps(4);
    assert!(has_custom(h.state(), layer), "Redo brings the mark back into effect");
    assert!(state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled());
}

#[test]
fn reset_black_white_on_one_layer_keeps_the_custom_mark_of_another() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, first) = app();
    app.run("layer.setAdjustment", json!({"layer": first.0, "reds": 120})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    type_reds(&mut h, "95");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Custom"));
    assert!(has_custom(h.state(), first));

    // A second, edited layer is reset before its own editor has drawn.
    h.state_mut().run("layer.newAdjustmentLayer.blackWhite", json!({})).unwrap();
    let second = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.setAdjustment", json!({"layer": second.0, "reds": 10})).unwrap();
    h.state_mut().ui.mask_target = false;
    fire(h.state_mut(), &cmd(PropertiesCommand::ResetBlackWhite));
    assert_eq!(black_white(h.state(), second).0, [40.0, 60.0, 40.0, 60.0, 20.0, 80.0]);
    assert!(has_custom(h.state(), first), "the first layer keeps its Custom mark");

    h.state_mut().run("layer.select", json!({"layer": first.0})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Custom"), "the first layer still shows Custom");
}

#[test]
fn reset_black_white_returns_a_custom_preset_at_default_values_to_default() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    app.run("layer.setAdjustment", json!({"layer": layer.0, "reds": 47})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    h.run_steps(4);
    type_reds(&mut h, "40");
    assert_eq!(black_white(h.state(), layer).0, [40.0, 60.0, 40.0, 60.0, 20.0, 80.0], "the values are the defaults again");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Custom"));
    assert!(state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled(), "Reset Black & White can clear the Custom mark");

    let before = history(h.state());
    fire(h.state_mut(), &cmd(PropertiesCommand::ResetBlackWhite));
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").value().as_deref(), Some("Default"));
    assert_eq!(history(h.state()), before, "no history state for a mark alone");
    assert!(!state(h.state(), &cmd(PropertiesCommand::ResetBlackWhite)).is_enabled(), "greyed again at defaults");
}

#[test]
fn black_white_menu_opens_by_keyboard_with_accessible_names_and_states() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, layer) = app();
    app.run("layer.setAdjustment", json!({"layer": layer.0, "reds": 85})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);

    // Focus the Properties Panel Menu button and open it via keyboard (Enter).
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);

    let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default().to_string();
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|node| label(&node) == "Close Tab Group"))
        .expect("the Properties panel menu opened by keyboard");
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let items: Vec<_> = popup.children_recursive().filter(|node| is_row(node.accesskit_node().role())).collect();
    let labels: Vec<String> = items.iter().map(&label).collect();
    let start = labels.iter().position(|l| l.starts_with("Auto-Select Parameter")).expect("Auto-Select Parameter is listed");
    assert_eq!(
        labels[start..],
        [
            "Auto-Select Parameter",
            "Auto-Select Targeted Adjustment Tool",
            "Save Black & White Preset…",
            "Load Black & White Preset…",
            "Delete Current Preset",
            "Reset Black & White",
            "Close",
            "Close Tab Group",
        ],
        "drawn menu order matches the reference: {labels:?}"
    );

    let node_named = |prefix: &str| items.iter().find(|n| label(n).starts_with(prefix)).unwrap_or_else(|| panic!("missing menu item {prefix}"));
    for disabled in
        ["Auto-Select Parameter", "Auto-Select Targeted Adjustment Tool", "Save Black & White Preset…", "Load Black & White Preset…", "Delete Current Preset"]
    {
        assert!(node_named(disabled).accesskit_node().is_disabled(), "{disabled} should be disabled in AccessKit");
    }
    for check in ["Auto-Select Parameter", "Auto-Select Targeted Adjustment Tool"] {
        assert_eq!(node_named(check).accesskit_node().toggled(), Some(Toggled::False), "{check} should expose unchecked state");
    }
    assert!(!node_named("Reset Black & White").accesskit_node().is_disabled(), "Reset Black & White should be enabled after an edit");
}

#[test]
fn reset_black_white_is_in_the_shortcut_list_without_a_black_white_layer() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = panel_docking::shortcut_panel_rows(&app);
    let (panel, label, _) = listed.iter().find(|(_, _, command)| command.id == cmd(PropertiesCommand::ResetBlackWhite)).expect("Reset Black & White is listed");
    assert_eq!((panel.as_str(), label.as_str()), (crate::i18n::t("Properties"), crate::i18n::t("Reset Black & White")));
}
