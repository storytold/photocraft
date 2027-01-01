//! #26663: the Properties panel menu of a Threshold adjustment layer lists Auto-Select Parameter, a separator and Reset
//! Threshold. Reset Threshold is greyed at the untouched level, lit after a change, and sets the default back as one
//! "Modify Threshold Layer" state. The dock ends the menu with a separator, Close and Close Tab Group, which do what
//! the tab menu's entries do.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::adjustments::PropertiesCommand;
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

fn auto_select() -> String {
    CommandRef::from(PropertiesCommand::AutoSelectParameter).id
}

fn reset() -> String {
    CommandRef::from(PropertiesCommand::ResetThreshold).id
}

/// A small RGB document with a Threshold layer on top, its settings (not its mask) shown in Properties.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.newAdjustmentLayer.threshold", json!({})).unwrap();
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

fn level(app: &PhotocraftApp, layer: LayerId) -> f32 {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::Threshold { level }) => *level,
        _ => panic!("a Threshold layer"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn a_threshold_layer_lists_auto_select_and_reset_in_order_with_no_presets() {
    let (mut app, layer) = app();
    assert_eq!(rows(&app), [Some(auto_select()), None, Some(reset())], "no preset entries, in the reference's order");

    // Auto-Select Parameter is the check item the adjustment kinds share: picking it here turns it on.
    let auto = |checked: bool| CommandState::new().checked(checked).title(crate::i18n::t("Auto-Select Parameter").to_string());
    assert_eq!(state(&app, &auto_select()), auto(false));
    fire(&mut app, &auto_select());
    assert_eq!(state(&app, &auto_select()), auto(true));

    // A targeted mask keeps today's menu: the mask rows, not the Threshold ones.
    if app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = rows(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "the mask tab keeps the mask rows: {masked:?}");
    for id in [reset(), auto_select()] {
        assert!(!masked.contains(&Some(id.clone())), "the mask tab does not list {id}: {masked:?}");
    }
}

/// The menu is not measured in Grayscale, CMYK, Lab or Indexed documents: a Threshold layer there keeps the menu it had.
#[test]
fn unmeasured_document_modes_keep_the_menu_without_threshold_rows() {
    for mode in ["grayscale", "cmyk", "lab", "indexed"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // The Indexed document is built in RGB with the Threshold layer, then its mode is set.
        app.run("file.new", json!({"width": 24, "height": 16, "mode": if mode == "indexed" { "rgb" } else { mode }})).unwrap();
        app.run("layer.newAdjustmentLayer.threshold", json!({})).unwrap();
        if mode == "indexed" {
            let state = app.session.active_mut().unwrap();
            std::sync::Arc::make_mut(state.doc_mut()).mode = photocraft_doc::ColorMode::Indexed;
        }
        app.ui.mask_target = false;
        let state = app.session.active().unwrap();
        assert_ne!(state.doc.mode, photocraft_doc::ColorMode::Rgb, "{mode}: the document is in the asked mode");
        let layer = state.active_layer.unwrap();
        assert!(matches!(state.doc.layer(layer).unwrap().content, LayerContent::Adjustment(Adjustment::Threshold { .. })), "{mode}: a Threshold layer");
        assert_eq!(rows(&app), Vec::<Option<String>>::new(), "{mode}: no Threshold rows");
    }
}

/// Keyboard Shortcuts lists the commands of every selection state, so Reset Threshold can take a key with no Threshold
/// layer active.
#[test]
fn reset_threshold_is_in_the_shortcut_list_without_a_threshold_layer() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = panel_docking::shortcut_panel_rows(&app);
    let (panel, label, _) = listed.iter().find(|(_, _, command)| command.id == reset()).expect("Reset Threshold is listed");
    assert_eq!((panel.as_str(), label.as_str()), (crate::i18n::t("Properties"), crate::i18n::t("Reset Threshold")));
}

#[test]
fn reset_threshold_is_greyed_at_the_default_and_sets_it_back_as_one_modify_state() {
    let (mut app, layer) = app();
    let default = 128.0 / 255.0;
    assert_eq!(level(&app, layer), default, "a new Threshold starts at 128");
    let label = |enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t("Reset Threshold").to_string());
    assert_eq!(state(&app, &reset()), label(false), "untouched level: greyed");

    // A greyed row fired anyway changes nothing.
    let before = history(&app);
    fire(&mut app, &reset());
    assert_eq!(history(&app), before, "the greyed row does nothing");

    app.run("layer.setAdjustment", json!({"layer": layer.0, "level": 200})).unwrap();
    assert!(level(&app, layer) > default, "the level moved up from the default");
    assert_eq!(state(&app, &reset()), label(true), "a changed level lights Reset Threshold");

    let before = history(&app);
    fire(&mut app, &reset());
    assert_eq!(level(&app, layer), default, "Reset Threshold sets the default level");
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one new History state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Threshold Layer"));
    assert_eq!(state(&app, &reset()), label(false), "greyed again at the default");

    app.run("edit.undo", json!({})).unwrap();
    assert!(level(&app, layer) > default, "one Undo takes the reset back");
}

/// The labels of the Properties panel menu as it is drawn for the active layer, top to bottom.
fn drawn_menu(mut app: Box<PhotocraftApp>) -> Vec<String> {
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    let at = h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
    let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default().to_string();
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|node| label(&node) == "Close Tab Group"))
        .expect("the Properties panel menu is open");
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    popup.children_recursive().filter(|node| is_row(node.accesskit_node().role())).map(|node| label(&node)).collect()
}

#[test]
fn the_threshold_menu_ends_with_only_close_and_close_tab_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (threshold, _) = app();
    let shown = drawn_menu(threshold);
    // The dock's own Tab Group submenu (#25389) stays above the layer's rows.
    let auto = shown.iter().position(|label| label == "Auto-Select Parameter").expect("the menu lists Auto-Select Parameter");
    assert_eq!(shown[auto..], ["Auto-Select Parameter", "Reset Threshold", "Close", "Close Tab Group"], "the reference's rows, in its order: {shown:?}");
}

/// The menu's Close and Close Tab Group are the dock's own commands, the ones the tab menu runs: picking Close in the
/// drawn menu hides the Properties panel.
#[test]
fn close_in_the_threshold_menu_closes_the_panel_as_the_tab_menu_does() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut app, _) = app();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "properties", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "properties", Some(true)).unwrap();
    let mut h = app_harness(app);
    let click = |h: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, at: egui::Pos2| {
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(4);
    };
    let button = h.get_by_role_and_label(Role::TabPanel, "Properties").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(&mut h, button);
    let close = h.get_by_role_and_label(Role::MenuItem, "Close").rect().center();
    click(&mut h, close);
    assert!(h.query_by_role_and_label(Role::TabPanel, "Properties").is_none(), "Close hid the Properties panel");
}
