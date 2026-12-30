//! The Properties flyout of a Hue/Saturation layer: measured order and separators, greyed unsupported
//! entries, and Reset restoring both the Master and the hidden Colorize sets as one history state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, ColorMode, LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::PhotocraftApp;
use crate::panels::registry;

fn hue_saturation_app() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    let hs = app.run("layer.newAdjustmentLayer.hueSaturation", json!({})).unwrap()["layer"].as_u64().unwrap();
    (app, ink, hs)
}

fn row_ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    let panel = registry::entry("properties").unwrap();
    (panel.rows)(app).into_iter().map(|row| match row {
        PanelRow::Command(command) => Some(command.id),
        PanelRow::Separator => None,
        _ => panic!("unexpected Properties row"),
    }).collect()
}

fn state(app: &PhotocraftApp, id: &str) -> CommandState {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(c, _)| c.id == id).map(|(_, s)| s.clone()).unwrap_or_else(|| panic!("a state for {id}"))
}

fn fire(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, &CommandRef::new(id)), "the Properties menu runs {id}");
}

fn adjustment(app: &PhotocraftApp, id: u64) -> Adjustment {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Adjustment(a) => a.clone(),
        other => panic!("{other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().to_vec()
}

#[test]
fn rows_are_in_measured_order_with_disabled_unsupported_entries() {
    let (mut app, ink, hs) = hue_saturation_app();
    assert_eq!(row_ids(&app), [
        Some(AUTO_SELECT_PARAMETER.into()), Some(AUTO_SELECT_TARGETED.into()), None,
        Some(SAVE_PRESET.into()), Some(LOAD_PRESET.into()), Some(DELETE_PRESET.into()), None,
        Some(REFRESH_PROMINENT.into()), Some(RESET.into()),
    ]);
    for (id, label) in [
        (AUTO_SELECT_PARAMETER, "Auto-Select Parameter"), (AUTO_SELECT_TARGETED, "Auto-Select Targeted Adjustment Tool"),
        (SAVE_PRESET, "Save Hue/Saturation Preset..."), (LOAD_PRESET, "Load Hue/Saturation Preset..."),
        (DELETE_PRESET, "Delete Current Preset"), (REFRESH_PROMINENT, "Refresh prominent colors"),
    ] {
        let s = state(&app, id);
        assert!(!s.is_enabled(), "{id} is greyed");
        let expected = if id == AUTO_SELECT_PARAMETER || id == AUTO_SELECT_TARGETED { CommandState::new().enabled(false).checked(false).title(label) } else { CommandState::new().enabled(false).title(label) };
        assert_eq!(s, expected, "{id} keeps its accessible name");
    }
    assert_eq!(state(&app, AUTO_SELECT_PARAMETER).is_checked(), Some(false));
    assert_eq!(state(&app, AUTO_SELECT_TARGETED).is_checked(), Some(false));
    assert!(!state(&app, RESET).is_enabled(), "Reset is greyed at the defaults");
    assert_eq!(state(&app, RESET), CommandState::new().enabled(false).title("Reset Hue/Saturation"));

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(row_ids(&app).is_empty(), "a pixel layer keeps the dock rows alone");
    app.run("layer.select", json!({"layer": hs})).unwrap();
    app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    assert_eq!(row_ids(&app).len(), 3, "a Vibrance layer keeps its own flyout");
}

#[test]
fn disabled_entries_refuse_dispatch_without_change_or_history() {
    let (mut app, _, hs) = hue_saturation_app();
    let before = (adjustment(&app, hs), history(&app));
    for id in [AUTO_SELECT_PARAMETER, AUTO_SELECT_TARGETED, SAVE_PRESET, LOAD_PRESET, DELETE_PRESET, REFRESH_PROMINENT, RESET] {
        fire(&mut app, id);
    }
    assert_eq!((adjustment(&app, hs), history(&app)), before, "greyed entries change nothing");
}

#[test]
fn reset_restores_master_and_hidden_colorize_as_one_history_state() {
    let (mut app, _, hs) = hue_saturation_app();
    app.run("layer.setAdjustment", json!({"layer": hs, "colorize": true, "hue": 100, "saturation": 50, "lightness": 0})).unwrap();
    app.run("layer.setAdjustment", json!({"layer": hs, "colorize": false, "hue": 20, "saturation": 10, "lightness": -5})).unwrap();
    assert!(matches!(adjustment(&app, hs), Adjustment::HueSaturation { inactive: Some(_), .. }), "a hidden Colorize set is held");
    assert!(state(&app, RESET).is_enabled());
    let before = history(&app).len();
    let pre_reset = adjustment(&app, hs);
    fire(&mut app, RESET);
    assert_eq!(adjustment(&app, hs), photocraft_engine::adjust_params::default_for("hueSaturation", ColorMode::Rgb).unwrap(), "Master and Colorize back to defaults");
    assert_eq!(history(&app).len(), before + 1, "one history state");
    assert_eq!(history(&app).last().map(String::as_str), Some("Modify Hue/Saturation Layer"));
    assert!(matches!(pre_reset, Adjustment::HueSaturation { inactive: Some(_), .. }), "the pre-Reset adjustment still holds the hidden Colorize set");
    assert!(app.session.undo());
    assert_eq!(adjustment(&app, hs), pre_reset, "Undo restores the exact pre-Reset adjustment, hidden Colorize set included");
}

#[test]
fn a_targeted_mask_keeps_the_mask_flyout_and_not_the_hue_saturation_rows() {
    let (mut app, _, hs) = hue_saturation_app();
    assert!(row_ids(&app).contains(&Some(RESET.into())), "settings view lists the Hue/Saturation rows");
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    assert_eq!(row_ids(&app), [
        Some("layersPanel:maskOptions".into()), None,
        Some("layersPanel:loadMask:add".into()), Some("layersPanel:loadMask:subtract".into()), Some("layersPanel:loadMask:intersect".into()),
    ], "a targeted mask routes to the existing mask flyout");
    let panel = registry::entry("properties").unwrap();
    let states = (panel.states)(&app, panel.id);
    assert!(states.iter().any(|(c, _)| c.id == "layersPanel:maskOptions"), "mask states are served");
    assert!(states.iter().all(|(c, _)| !c.id.starts_with("propertiesPanel:hueSaturation:")), "no Hue/Saturation state while the mask is targeted");
    app.ui.mask_target = false;
    assert!(row_ids(&app).contains(&Some(RESET.into())), "back to the settings view restores the Hue/Saturation rows");
    let _ = hs;
}

/// The rendered rows of the open menu holding `marker`: label, check state and disabled flag, top to bottom.
fn open_menu(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, marker: &str) -> Vec<(String, Option<bool>, bool)> {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .map(|menu| {
            let mut rows: Vec<(f32, String, Option<bool>, bool)> = menu.children_recursive().filter(|node| is_row(node.accesskit_node().role())).map(|node| {
                let n = node.accesskit_node();
                (node.rect().center().y, n.label().unwrap_or_default().to_string(), n.toggled().map(|t| t == Toggled::True), n.is_disabled())
            }).collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, label, checked, disabled)| (label, checked, disabled)).collect::<Vec<_>>()
        })
        .filter(|rows| rows.iter().any(|(label, _, _)| label == marker))
        .min_by_key(Vec::len)
        .unwrap_or_else(|| panic!("an open menu shows {marker}"))
}

/// Opens the Properties panel menu by keyboard: focus on its menu button, then Enter.
fn open_by_keyboard(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    let button = h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu");
    button.focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").is_focused(), "the Panel Menu button takes keyboard focus");
    h.key_press(egui::Key::Enter);
    h.run_steps(12);
}

#[test]
fn the_flyout_opens_by_keyboard_with_named_unchecked_disabled_auto_select_entries() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, _) = hue_saturation_app();
    crate::panels::panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    open_by_keyboard(&mut h);
    let rows = open_menu(&h, "Reset Hue/Saturation");
    let labels: Vec<&str> = rows.iter().map(|(label, _, _)| label.as_str()).collect();
    let at = |name: &str| labels.iter().position(|label| *label == name).unwrap_or_else(|| panic!("the menu names {name}: {labels:?}"));
    let order = [
        "Auto-Select Parameter", "Auto-Select Targeted Adjustment Tool", "Save Hue/Saturation Preset...", "Load Hue/Saturation Preset...",
        "Delete Current Preset", "Refresh prominent colors", "Reset Hue/Saturation", "Close", "Close Tab Group",
    ];
    assert!(order.windows(2).all(|pair| at(pair[0]) < at(pair[1])), "measured order, then the dock rows: {labels:?}");
    for name in ["Auto-Select Parameter", "Auto-Select Targeted Adjustment Tool"] {
        let (_, checked, disabled) = rows[at(name)];
        assert_eq!(checked, Some(false), "{name} renders unchecked");
        assert!(disabled, "{name} renders disabled");
    }
    for name in ["Save Hue/Saturation Preset...", "Load Hue/Saturation Preset...", "Delete Current Preset", "Refresh prominent colors", "Reset Hue/Saturation"] {
        assert!(rows[at(name)].2, "{name} renders disabled at the defaults");
    }
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    let focused = h.query_all_by(|node| node.is_focused()).find(|node| node.accesskit_node().role() == egui::accesskit::Role::MenuItem || node.accesskit_node().role() == egui::accesskit::Role::MenuItemCheckBox || node.accesskit_node().role() == egui::accesskit::Role::MenuItemRadio);
    if let Some(node) = focused {
        assert!(!node.accesskit_node().is_disabled(), "ArrowDown does not land on a disabled entry: {:?}", node.accesskit_node().label());
    }
}
