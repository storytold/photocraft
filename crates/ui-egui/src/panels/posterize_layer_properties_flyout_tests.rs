//! #25890: the Properties panel menu of a Posterize adjustment layer lists Auto-Select Parameter, a separator and Reset
//! Posterize. Reset Posterize is greyed at the default levels, lit after a change, and sets the default back as one
//! "Modify Posterize Layer" state. The dock ends the menu with only Close and Close Tab Group.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

use super::{AUTO_SELECT_PARAMETER, POSTERIZE_RESET};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};

/// A small RGB document with a Posterize layer on top, its settings (not its mask) shown in Properties.
fn app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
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

fn levels(app: &PhotocraftApp, layer: LayerId) -> u32 {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Adjustment(Adjustment::Posterize { levels }) => *levels,
        _ => panic!("a Posterize layer"),
    }
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn a_posterize_layer_lists_auto_select_and_reset_in_order_with_no_presets() {
    let (mut app, layer) = app();
    let expected = [Some(AUTO_SELECT_PARAMETER), None, Some(POSTERIZE_RESET)];
    assert_eq!(rows(&app), expected.map(|row| row.map(str::to_owned)), "no preset entries, in the reference's order");

    // Each row has an accessible name; Auto-Select Parameter is greyed and unchecked.
    let label = |text: &str, enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t(text).to_string());
    assert_eq!(state(&app, AUTO_SELECT_PARAMETER), label("Auto-Select Parameter", false).checked(false));

    // A targeted mask keeps today's menu: the mask rows, not the Posterize ones.
    let has_mask = app.session.active().unwrap().doc.layer(layer).unwrap().mask.is_some();
    if !has_mask {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.ui.mask_target = true;
    app.ui.properties_layer = None;
    let masked = rows(&app);
    assert!(masked.contains(&Some(crate::panels::layers_tree::MASK_OPTIONS.to_owned())), "the mask tab keeps the mask rows: {masked:?}");
    for id in [POSTERIZE_RESET, AUTO_SELECT_PARAMETER] {
        assert!(!masked.contains(&Some(id.to_owned())), "the mask tab does not list {id}: {masked:?}");
    }
}

/// The menu is not measured in CMYK, Lab or Indexed documents: a Posterize layer there keeps the menu it had.
#[test]
fn unmeasured_document_modes_keep_the_menu_without_posterize_rows() {
    for mode in ["cmyk", "lab", "indexed"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // The Indexed document is built in RGB with the Posterize layer, then its mode is set.
        app.run("file.new", json!({"width": 24, "height": 16, "mode": if mode == "indexed" { "rgb" } else { mode }})).unwrap();
        app.run("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
        if mode == "indexed" {
            let state = app.session.active_mut().unwrap();
            std::sync::Arc::make_mut(state.doc_mut()).mode = photocraft_doc::ColorMode::Indexed;
        }
        app.ui.mask_target = false;
        let state = app.session.active().unwrap();
        assert_ne!(state.doc.mode, photocraft_doc::ColorMode::Rgb, "{mode}: the document is in the asked mode");
        let layer = state.active_layer.unwrap();
        assert!(matches!(state.doc.layer(layer).unwrap().content, LayerContent::Adjustment(Adjustment::Posterize { .. })), "{mode}: a Posterize layer");
        assert_eq!(rows(&app), Vec::<Option<String>>::new(), "{mode}: no Posterize rows");
        assert!(!super::closing_rows_only(&app), "{mode}: the dock keeps every row");
    }
}

/// Keyboard Shortcuts lists the commands of every selection state, so Reset Posterize can take a key with no Posterize
/// layer active.
#[test]
fn reset_posterize_is_in_the_shortcut_list_without_a_posterize_layer() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let listed = panel_docking::shortcut_panel_rows(&app);
    let (panel, label, _) = listed.iter().find(|(_, _, command)| command.id == POSTERIZE_RESET).expect("Reset Posterize is listed");
    assert_eq!((panel.as_str(), label.as_str()), (crate::i18n::t("Properties"), crate::i18n::t("Reset Posterize")));
}

#[test]
fn reset_posterize_is_greyed_at_the_default_and_sets_it_back_as_one_modify_state() {
    let (mut app, layer) = app();
    let default = levels(&app, layer);
    let label = |enabled: bool| CommandState::new().enabled(enabled).title(crate::i18n::t("Reset Posterize").to_string());
    assert_eq!(state(&app, POSTERIZE_RESET), label(false), "untouched levels: greyed");

    // A greyed row fired anyway changes nothing.
    let before = history(&app);
    fire(&mut app, POSTERIZE_RESET);
    fire(&mut app, AUTO_SELECT_PARAMETER);
    assert_eq!(history(&app), before, "the greyed rows do nothing");

    app.run("layer.setAdjustment", json!({"layer": layer.0, "levels": default + 6})).unwrap();
    assert_ne!(levels(&app, layer), default);
    assert_eq!(state(&app, POSTERIZE_RESET), label(true), "a changed levels value lights Reset Posterize");

    let before = history(&app);
    fire(&mut app, POSTERIZE_RESET);
    assert_eq!(levels(&app, layer), default, "Reset Posterize sets the default levels");
    let after = history(&app);
    assert_eq!(after.len(), before.len() + 1, "one new History state: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Modify Posterize Layer"));
    assert_eq!(state(&app, POSTERIZE_RESET), label(false), "greyed again at the default");

    app.run("edit.undo", json!({})).unwrap();
    assert_ne!(levels(&app, layer), default, "one Undo takes the reset back");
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
fn the_posterize_menu_ends_with_only_close_and_close_tab_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (posterize, _) = app();
    let shown = drawn_menu(posterize);
    let reset = shown.iter().position(|label| label == "Reset Posterize").expect("the menu lists Reset Posterize");
    assert_eq!(shown[reset + 1..], ["Close", "Close Tab Group"], "only the closing rows follow Reset Posterize: {shown:?}");

    // The mask tab's menu keeps every row the dock shows.
    let (mut masked, layer) = app();
    if masked.session.active().unwrap().doc.layer(layer).unwrap().mask.is_none() {
        masked.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    masked.ui.mask_target = true;
    masked.ui.properties_layer = None;
    let shown = drawn_menu(masked);
    let close = shown.iter().position(|label| label == "Close").expect("the dock's Close row");
    let mask = shown.iter().position(|label| label == "Intersect Mask With Selection").expect("the mask rows");
    assert!(close > mask + 1, "the dock's rows ahead of Close stay on the mask menu: {shown:?}");
    assert!(shown.len() > close + 2, "and so do its rows after Close Tab Group: {shown:?}");
}
