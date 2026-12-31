//! #31876: the Properties panel menu of a Selective Color layer lists Auto-Select Parameter ― Save Selective Color
//! Preset… · Load Selective Color Preset… · Delete Current Preset ― Reset Selective Color, then the dock's Close and
//! Close Tab Group. The preset entries are greyed until the preset commands exist (#26547). Reset Selective Color is
//! greyed while every value is 0; otherwise it sets the nine ranges to 0, keeps the method and records one "Modify
//! Selective Color Layer" state. Auto-Select Parameter is the check item the adjustment kinds share.
//!
//! The command ids are written out, so the tests read the menu as the dock and an agent see it.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::{panel_docking, registry};

const AUTO_SELECT: &str = "properties.auto_select_parameter";
const SAVE: &str = "properties.save_selective_color_preset";
const LOAD: &str = "properties.load_selective_color_preset";
const DELETE: &str = "properties.delete_selective_color_preset";
const RESET: &str = "properties.reset_selective_color";

/// A document with a pixel layer "Ink" and a Selective Color layer above it, which is active with its settings (not
/// its mask) shown.
fn app() -> (Box<PhotocraftApp>, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    let ink = app.run("layer.new.layer", json!({"name": "Ink"})).unwrap()["layer"].as_u64().unwrap();
    let selective = app.run("layer.newAdjustmentLayer.selectiveColor", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.ui.mask_target = false;
    (app, ink, selective)
}

/// The panel menu's own rows, by command id; a separator is `None`.
fn rows(app: &PhotocraftApp) -> Vec<Option<String>> {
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

fn state(app: &PhotocraftApp, id: &str) -> Option<CommandState> {
    let panel = registry::entry("properties").unwrap();
    (panel.states)(app, panel.id).iter().find(|(command, _)| command.id == id).map(|(_, state)| state.clone())
}

fn fire(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(app, &ctx, &CommandRef::new(id)), "the Properties menu runs {id}");
}

fn values(app: &PhotocraftApp, id: u64) -> (bool, [[f32; 4]; 9]) {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Adjustment(Adjustment::SelectiveColor { relative, adjustments }) => (*relative, *adjustments),
        other => panic!("{other:?}"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn a_selective_color_layer_lists_auto_select_the_presets_and_reset_in_order() {
    let (mut app, ink, _) = app();
    assert_eq!(
        rows(&app),
        [Some(AUTO_SELECT.to_owned()), None, Some(SAVE.to_owned()), Some(LOAD.to_owned()), Some(DELETE.to_owned()), None, Some(RESET.to_owned())],
        "the reference's order and separators"
    );

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(rows(&app).is_empty(), "a pixel layer keeps the dock's rows alone");
    // Exposure: a kind with no menu rows of its own (Levels has its own since #25709).
    app.run("layer.newAdjustmentLayer.exposure", json!({})).unwrap();
    assert!(rows(&app).is_empty(), "another adjustment kind keeps today's menu");
}

#[test]
fn a_targeted_mask_keeps_the_mask_rows() {
    let (mut app, _, selective) = app();
    if app.session.active().unwrap().doc.layer(LayerId(selective)).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = rows(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "the mask rows: {masked:?}");
    for id in [AUTO_SELECT, SAVE, LOAD, DELETE, RESET] {
        assert!(!masked.contains(&Some(id.to_owned())), "the mask tab does not list {id}: {masked:?}");
    }
}

#[test]
fn the_preset_entries_are_named_and_greyed_and_do_nothing_when_fired() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, selective) = app();
    app.run("layer.setAdjustment", json!({"layer": selective, "reds": [10, 0, 0, 0]})).unwrap();
    for (id, title) in [(SAVE, "Save Selective Color Preset…"), (LOAD, "Load Selective Color Preset…"), (DELETE, "Delete Current Preset")] {
        assert_eq!(state(&app, id), Some(CommandState::new().enabled(false).title(title)), "{title} is greyed");
        let before = (history(&app), values(&app, selective));
        fire(&mut app, id);
        assert_eq!((history(&app), values(&app, selective)), before, "{title} changes nothing");
    }
}

#[test]
fn auto_select_parameter_is_a_check_item_that_keeps_its_state() {
    let (mut app, _, _) = app();
    let auto = |checked: bool| Some(CommandState::new().checked(checked).title(crate::i18n::t("Auto-Select Parameter").to_string()));
    assert_eq!(state(&app, AUTO_SELECT), auto(false), "off by default");
    fire(&mut app, AUTO_SELECT);
    assert_eq!(state(&app, AUTO_SELECT), auto(true), "on once picked");
    fire(&mut app, AUTO_SELECT);
    assert_eq!(state(&app, AUTO_SELECT), auto(false), "off again");
}

#[test]
fn reset_is_greyed_at_zero_and_sets_every_range_to_zero_keeping_the_method_as_one_modify_state() {
    let (mut app, _, selective) = app();
    let label = |enabled: bool| Some(CommandState::new().enabled(enabled).title(crate::i18n::t("Reset Selective Color").to_string()));
    assert_eq!(state(&app, RESET), label(false), "every value 0: greyed");
    let before = history(&app);
    fire(&mut app, RESET);
    assert_eq!(history(&app), before, "the greyed row does nothing");

    app.run("layer.setAdjustment", json!({"layer": selective, "method": "absolute", "reds": [10, -20, 0, 5], "blacks": [0, 0, 0, -30]})).unwrap();
    assert_eq!(state(&app, RESET), label(true), "a value set lights Reset Selective Color");

    let before = history(&app);
    fire(&mut app, RESET);
    assert_eq!(values(&app, selective), (false, [[0.0; 4]; 9]), "every range 0, Absolute kept");
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one new History state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Selective Color Layer"));
    assert_eq!(state(&app, RESET), label(false), "greyed again at 0");

    app.run("edit.undo", json!({})).unwrap();
    let (relative, ranges) = values(&app, selective);
    assert!(!relative);
    assert_eq!((ranges[0], ranges[8]), ([10.0, -20.0, 0.0, 5.0], [0.0, 0.0, 0.0, -30.0]), "one Undo takes the reset back");
}

/// Keyboard Shortcuts lists the commands of every selection state, so Reset Selective Color can take a key with no
/// Selective Color layer active.
#[test]
fn reset_selective_color_is_in_the_shortcut_list_without_a_selective_color_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = panel_docking::shortcut_panel_rows(&app);
    let (panel, label, _) = listed.iter().find(|(_, _, command)| command.id == RESET).expect("Reset Selective Color is listed");
    assert_eq!((panel.as_str(), label.as_str()), ("Properties", "Reset Selective Color"));
}

/// One entry of the open menu: accessible name, check state (`None` for a plain entry) and whether it is greyed.
type Entry = (String, Option<bool>, bool);

/// The entries of the open panel menu that holds `marker`, top to bottom.
fn open_menu(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, marker: &str) -> Vec<Entry> {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    h.query_all_by_role(Role::Menu)
        .map(|menu| {
            let mut rows: Vec<(f32, Entry)> = menu
                .children_recursive()
                .filter(|node| is_row(node.accesskit_node().role()))
                .map(|node| {
                    let n = node.accesskit_node();
                    (node.rect().center().y, (n.label().unwrap_or_default().to_string(), n.toggled().map(|t| t == Toggled::True), n.is_disabled()))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, entry)| entry).collect::<Vec<_>>()
        })
        .filter(|rows| rows.iter().any(|(label, ..)| label == marker))
        .min_by_key(Vec::len)
        .unwrap_or_default()
}

/// Opens the Properties panel menu by keyboard: focus on its menu button, then Enter.
fn open_by_keyboard(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

#[test]
fn the_menu_opens_by_keyboard_with_named_entries_in_order_ending_with_close_and_close_tab_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _, selective) = app();
    app.run("layer.setAdjustment", json!({"layer": selective, "cyans": [0, 15, 0, 0]})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    open_by_keyboard(&mut h);
    let shown = open_menu(&h, "Reset Selective Color");
    let entry = |name: &str, checked: Option<bool>, greyed: bool| (name.to_owned(), checked, greyed);
    let start =
        shown.iter().position(|(label, ..)| label == "Auto-Select Parameter").unwrap_or_else(|| panic!("the menu lists Auto-Select Parameter: {shown:?}"));
    assert_eq!(
        shown[start..],
        [
            entry("Auto-Select Parameter", Some(false), false),
            entry("Save Selective Color Preset…", None, true),
            entry("Load Selective Color Preset…", None, true),
            entry("Delete Current Preset", None, true),
            entry("Reset Selective Color", None, false),
            entry("Close", None, false),
            entry("Close Tab Group", None, false),
        ],
        "the entries in order, with their check and greyed states: {shown:?}"
    );

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    fire(h.state_mut(), AUTO_SELECT);
    h.run_steps(2);
    open_by_keyboard(&mut h);
    let shown = open_menu(&h, "Reset Selective Color");
    assert_eq!(shown.iter().find(|(label, ..)| label == "Auto-Select Parameter").map(|e| e.1), Some(Some(true)), "checked once on: {shown:?}");
}
