//! #25646: the Properties panel menu of an Exposure adjustment layer lists Auto-Select Parameter, the Save / Load /
//! Delete preset entries, and Reset Exposure in that order and those groups, before the dock's Close and Close Tab
//! Group rows. Reset Exposure is greyed at the defaults (0 / 0 / 1) and restores them as one "Modify Exposure Layer"
//! history state. Save, Load and Delete Current Preset are greyed until Exposure presets (#9265) land.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::{PropertiesCommand, RESET};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

fn cmd(command: PropertiesCommand) -> CommandRef {
    CommandRef::from(command)
}

/// A small RGB document with a pixel layer "Ink" and an Exposure adjustment layer on top, its settings shown in
/// Properties (not its mask).
fn exposure_app() -> (Box<PhotocraftApp>, u64, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.newAdjustmentLayer.exposure", json!({})).unwrap();
    let exposure = app.session.active().unwrap().active_layer.unwrap();
    app.ui.mask_target = false;
    (app, ink, exposure)
}

fn row_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect()
}

fn state(app: &PhotocraftApp, command: &CommandRef) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(c, _)| c == command).map(|(_, s)| s.clone()).expect("a state for each row")
}

fn fire(app: &mut PhotocraftApp, command: &CommandRef) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, command), "the Properties menu runs {}", command.id);
}

fn exposure_values(app: &PhotocraftApp, layer: LayerId) -> (f32, f32, f32) {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::Exposure { exposure, offset, gamma }) => (*exposure, *offset, *gamma),
        other => panic!("an Exposure layer, got {other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn an_exposure_layer_lists_its_entries_in_order_with_separators_and_greying_rules() {
    let (mut app, _, layer) = exposure_app();
    let auto_select = cmd(PropertiesCommand::AutoSelectParameter);
    let save = cmd(PropertiesCommand::SaveExposurePreset);
    let load = cmd(PropertiesCommand::LoadExposurePreset);
    let delete = cmd(PropertiesCommand::DeleteExposurePreset);
    let reset = cmd(PropertiesCommand::ResetExposure);

    assert_eq!(
        row_ids(&app),
        [Some(auto_select.id.clone()), None, Some(save.id.clone()), Some(load.id.clone()), Some(delete.id.clone()), None, Some(reset.id.clone()),]
    );

    let label = |id: &str, enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t(id).to_string());
    assert_eq!(state(&app, &auto_select), label("Auto-Select Parameter", true).checked(false));
    assert_eq!(state(&app, &save), label("Save Exposure Preset…", false), "unavailable until Exposure presets land");
    assert_eq!(state(&app, &load), label("Load Exposure Preset…", false), "unavailable until Exposure presets land");
    assert_eq!(state(&app, &delete), label("Delete Current Preset", false), "greyed for Default and Custom");
    assert_eq!(state(&app, &reset), label("Reset Exposure", false), "greyed at 0 / 0 / 1");

    // Firing the greyed preset entries (as automation can) records nothing and says presets are not available.
    let before = history(&app);
    for command in [&save, &load, &delete] {
        app.ui.status.clear();
        app.ui.status_error = false;
        fire(&mut app, command);
        assert!(!app.ui.status.is_empty());
        assert!(app.ui.status_error);
    }
    assert_eq!(history(&app), before);

    // With the layer's mask targeted, Properties keeps the mask menu rather than the Exposure entries.
    if app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = row_ids(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "{masked:?}");
    assert!(!masked.contains(&Some(reset.id)), "mask tab does not list Reset Exposure: {masked:?}");
}

#[test]
fn reset_exposure_is_greyed_at_defaults_and_restores_them_as_one_modify_state() {
    let (mut app, _, layer) = exposure_app();
    let reset = cmd(PropertiesCommand::ResetExposure);
    let label = |enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t("Reset Exposure").to_string());

    assert_eq!(exposure_values(&app, layer), (0.0, 0.0, 1.0));
    assert_eq!(state(&app, &reset), label(false));

    // Firing Reset Exposure while greyed records no history state.
    let before = history(&app);
    fire(&mut app, &reset);
    assert_eq!(history(&app), before);

    // Modifying any one of Exposure, Offset or Gamma Correction lights Reset Exposure.
    for (patch, expected) in [
        (json!({"layer": layer.0, "exposure": 1.25}), (1.25, 0.0, 1.0)),
        (json!({"layer": layer.0, "exposure": 0.0, "offset": 0.05}), (0.0, 0.05, 1.0)),
        (json!({"layer": layer.0, "offset": 0.0, "gamma": 1.5}), (0.0, 0.0, 1.5)),
    ] {
        app.run("layer.setAdjustment", patch).unwrap();
        assert_eq!(exposure_values(&app, layer), expected);
        assert_eq!(state(&app, &reset), label(true));
    }

    // Set all three away from defaults, then run Reset Exposure.
    app.run("layer.setAdjustment", json!({"layer": layer.0, "exposure": 1.5, "offset": -0.05, "gamma": 1.4})).unwrap();
    let edited = exposure_values(&app, layer);
    assert_ne!(edited, (0.0, 0.0, 1.0));

    let before = history(&app);
    fire(&mut app, &reset);
    assert_eq!(exposure_values(&app, layer), (0.0, 0.0, 1.0), "Exposure 0, Offset 0, Gamma Correction 1");
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one history state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Exposure Layer"));
    assert_eq!(state(&app, &reset), label(false), "greyed again at the defaults");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(exposure_values(&app, layer), edited, "one Undo brings back the edited values");
    assert_eq!(state(&app, &reset), label(true));
}

#[test]
fn auto_select_parameter_keeps_its_check_state_and_other_layers_keep_their_rows() {
    let (mut app, ink, exposure) = exposure_app();
    let auto_select = cmd(PropertiesCommand::AutoSelectParameter);

    fire(&mut app, &auto_select);
    assert_eq!(state(&app, &auto_select).is_checked(), Some(true));
    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock's rows alone");
    app.run("layer.select", json!({"layer": exposure.0})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(state(&app, &auto_select).is_checked(), Some(true), "check state persists across selection changes");

    // Other adjustment layers keep their own menus unchanged.
    app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(row_ids(&app), [Some(auto_select.id.clone()), None, Some(RESET.to_owned())]);

    app.run("layer.newAdjustmentLayer.photoFilter", json!({})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(row_ids(&app), [Some(auto_select.id.clone()), None, Some(cmd(PropertiesCommand::ResetPhotoFilters).id)]);

    app.run("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
    app.ui.mask_target = false;
    assert_eq!(row_ids(&app), [Some(auto_select.id.clone()), None, Some(cmd(PropertiesCommand::ResetPosterize).id)]);

    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    app.ui.mask_target = false;
    assert!(row_ids(&app).contains(&Some(super::masks_flyout::LEVELS_RESET.to_owned())));
}

#[test]
fn reset_exposure_is_in_the_shortcut_list_without_an_exposure_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = panel_docking::shortcut_panel_rows(&app);
    let reset = cmd(PropertiesCommand::ResetExposure);
    assert!(
        listed.iter().any(|(panel, label, command)| panel == "Properties" && label == "Reset Exposure" && *command == reset),
        "Properties \u{203a} Reset Exposure is listed"
    );
}

/// Opens the Properties panel menu by keyboard: focus its menu button, then press Enter.
fn open_by_keyboard(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(12);
}

/// The entries of the open panel menu containing `marker`, top to bottom: (label, enabled, toggled).
fn open_menu(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, marker: &str) -> Vec<(String, bool, Option<bool>)> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .map(|menu| {
            let mut rows: Vec<(f32, String, bool, Option<bool>)> = menu
                .children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| {
                    let n = node.accesskit_node();
                    (node.rect().center().y, n.label().unwrap_or_default().to_string(), !n.is_disabled(), n.toggled().map(|t| t == Toggled::True))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, label, enabled, checked)| (label, enabled, checked)).collect::<Vec<_>>()
        })
        .filter(|rows| rows.iter().any(|(label, _, _)| label == marker))
        .min_by_key(Vec::len)
        .unwrap_or_default()
}

#[test]
fn the_exposure_menu_opens_by_keyboard_with_accessible_names_and_states() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, layer) = exposure_app();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);

    open_by_keyboard(&mut h);
    let rows = open_menu(&h, "Reset Exposure");
    let start = rows.iter().position(|(label, _, _)| label == "Auto-Select Parameter").unwrap_or_else(|| panic!("Auto-Select Parameter in {rows:?}"));
    let entries = &rows[start..];
    let labels: Vec<&str> = entries.iter().map(|(label, _, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        ["Auto-Select Parameter", "Save Exposure Preset…", "Load Exposure Preset…", "Delete Current Preset", "Reset Exposure", "Close", "Close Tab Group",],
        "menu order and closing rows: {rows:?}"
    );
    assert_eq!(entries[0], ("Auto-Select Parameter".into(), true, Some(false)));
    assert_eq!(entries[1], ("Save Exposure Preset…".into(), false, None));
    assert_eq!(entries[2], ("Load Exposure Preset…".into(), false, None));
    assert_eq!(entries[3], ("Delete Current Preset".into(), false, None));
    assert_eq!(entries[4], ("Reset Exposure".into(), false, None));

    // Close menu, modify Exposure, toggle Auto-Select Parameter, reopen by keyboard and verify states update.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.state_mut().run("layer.setAdjustment", json!({"layer": layer.0, "exposure": 1.0})).unwrap();
    fire(h.state_mut(), &cmd(PropertiesCommand::AutoSelectParameter));
    h.run_steps(2);

    open_by_keyboard(&mut h);
    let rows = open_menu(&h, "Reset Exposure");
    let start = rows.iter().position(|(label, _, _)| label == "Auto-Select Parameter").unwrap_or_else(|| panic!("Auto-Select Parameter in {rows:?}"));
    assert_eq!(rows[start], ("Auto-Select Parameter".into(), true, Some(true)));
    assert_eq!(rows[start + 4], ("Reset Exposure".into(), true, None));
}
