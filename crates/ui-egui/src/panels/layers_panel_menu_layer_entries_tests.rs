//! The Layers panel menu's delete, blending, frame, smart object, layer style and copy entries (#31439): offered where
//! they apply to the selected layers, left out elsewhere, and run as the Layer menu's commands.

use craft::ui::menu::PanelRow;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use super::{command_states, panel_rows, shortcut_rows};
use crate::PhotocraftApp;
use crate::panels::panel_docking::panel_row_command;

const DELETE: &str = "layer.delete";
const DELETE_HIDDEN: &str = "layer.delete.hiddenLayers";
const BLENDING: &str = "layer.layerStyle.blendingOptions";
const FRAME: &str = "layer.new.frameFromLayers";
const ARTBOARD: &str = "layer.new.artboardFromLayers";
const CONVERT: &str = "layer.smartObjects.convertToSmartObject";
const MASK_ALL: &str = "layer.maskAllObjects";
const COPY_STYLE: &str = "layer.layerStyle.copyLayerStyle";
const CLEAR_STYLE: &str = "layer.layerStyle.clear";
const RASTERIZE_STYLE: &str = "layer.rasterize.layerStyle";
const COPY_CSS: &str = "layer.copyCSS";
const COPY_SVG: &str = "layer.copySvg";

/// The entries of this item, in the menu's order.
const ENTRIES: [&str; 12] = [DELETE, DELETE_HIDDEN, BLENDING, ARTBOARD, FRAME, CONVERT, MASK_ALL, COPY_STYLE, CLEAR_STYLE, RASTERIZE_STYLE, COPY_CSS, COPY_SVG];

/// A Background, a hidden layer "Hidden", and the painted layer "Red" with a Drop Shadow, which is active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    crate::layers_panel_nodes::painted_layer(&mut app, "Hidden");
    app.run("layer.hideLayers", json!({})).unwrap();
    styled_layer(&mut app, "Red");
    app
}

fn styled_layer(app: &mut PhotocraftApp, name: &str) -> u64 {
    let id = crate::layers_panel_nodes::painted_layer(app, name);
    app.run("layer.layerStyle.dropShadow", json!({})).unwrap();
    id.0
}

/// Which of [`ENTRIES`] the menu shows, in its order.
fn shown(app: &PhotocraftApp) -> Vec<&'static str> {
    panel_rows(app).iter().filter_map(panel_row_command).filter_map(|c| ENTRIES.into_iter().find(|id| *id == c.id)).collect()
}

fn without(left_out: &[&str]) -> Vec<&'static str> {
    ENTRIES.into_iter().filter(|id| !left_out.contains(id)).collect()
}

/// The text of the menu's row for `id`, where the panel names it.
fn label(app: &PhotocraftApp, id: &str) -> Option<String> {
    panel_rows(app).into_iter().find_map(|row| match row {
        PanelRow::Labelled(label, c) if c.id == id => Some(label.as_str().to_owned()),
        _ => None,
    })
}

#[test]
fn a_pixel_layer_with_an_effect_offers_every_entry_live() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = app();
    assert_eq!(shown(&app), ENTRIES);
    let states = command_states(&app);
    for id in ENTRIES {
        assert!(states.iter().any(|(c, s)| c.id == id && s.is_enabled()), "{id} has a live state");
    }
    assert_eq!(label(&app, DELETE).as_deref(), Some("Delete Layer"));
}

#[test]
fn entries_leave_the_menu_with_what_they_act_on() {
    let mut app = app();
    // Without its effect the layer is a plain pixel layer, which has the short menu while that is on.
    app.run("prefs.set", json!({"path": "interface.simplifiedLayerMenus", "value": false})).unwrap();
    app.run(CLEAR_STYLE, json!({})).unwrap();
    app.run(DELETE_HIDDEN, json!({})).unwrap();
    assert_eq!(shown(&app), without(&[DELETE_HIDDEN, COPY_STYLE, CLEAR_STYLE, RASTERIZE_STYLE]));
}

/// Lock All on a hidden layer greys Delete Hidden Layers in the Layer menu (#30491); the panel menu keeps the row, greyed.
#[test]
fn delete_hidden_layers_stays_greyed_while_a_hidden_layer_has_lock_all() {
    let mut app = app();
    app.run("prefs.set", json!({"path": "interface.simplifiedLayerMenus", "value": false})).unwrap();
    let red = app.session.active().unwrap().active_layer.unwrap().0;
    let hidden = app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == "Hidden").map(|(_, _, l)| l.id.0).unwrap();
    let state = |app: &PhotocraftApp| command_states(app).into_iter().find(|(c, _)| c.id == DELETE_HIDDEN).map(|(_, s)| s.is_enabled());

    app.run("layer.select", json!({"layer": hidden})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    app.run("layer.select", json!({"layer": red})).unwrap();
    assert_eq!(shown(&app), ENTRIES);
    assert_eq!(state(&app), Some(false));

    // Without a hidden layer there is nothing to delete, and the row leaves the menu.
    app.run("layer.showLayers", json!({"layer": hidden})).unwrap();
    assert!(!shown(&app).contains(&DELETE_HIDDEN));
}

#[test]
fn a_fully_locked_layer_offers_no_delete_blending_or_conversion() {
    let mut app = app();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let shown = shown(&app);
    for id in [DELETE, BLENDING, CONVERT] {
        assert!(!shown.contains(&id), "{id}: {shown:?}");
    }
    assert!(shown.contains(&COPY_STYLE), "{shown:?}");
}

#[test]
fn each_layer_kind_offers_what_was_measured_for_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert_eq!(shown(&app), without(&[FRAME, COPY_STYLE, CLEAR_STYLE, RASTERIZE_STYLE, COPY_CSS, COPY_SVG]), "adjustment");

    styled_layer(&mut app, "Object");
    app.run(CONVERT, json!({})).unwrap();
    let smart = shown(&app);
    assert!(smart.contains(&MASK_ALL) && smart.contains(&FRAME), "smart object: {smart:?}");
    assert!(!smart.contains(&COPY_CSS) && !smart.contains(&COPY_SVG), "smart object: {smart:?}");

    crate::layers_panel_nodes::painted_layer(&mut app, "Child");
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    assert_eq!(shown(&app), without(&[FRAME, MASK_ALL, COPY_STYLE, CLEAR_STYLE, RASTERIZE_STYLE]), "group");
    assert_eq!(label(&app, DELETE).as_deref(), Some("Delete Group"));

    let background = app.session.active().unwrap().doc.background().unwrap().id.0;
    app.run("layer.select", json!({"layer": background})).unwrap();
    let shown = shown(&app);
    assert!(shown.contains(&CONVERT) && shown.contains(&COPY_CSS), "Background: {shown:?}");
    for id in [BLENDING, COPY_STYLE, CLEAR_STYLE, RASTERIZE_STYLE] {
        assert!(!shown.contains(&id), "Background, {id}: {shown:?}");
    }
}

#[test]
fn an_empty_or_hidden_group_offers_no_copy_css_or_svg() {
    let mut app = app();
    crate::layers_panel_nodes::painted_layer(&mut app, "Child");
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let shown_now = shown(&app);
    assert!(shown_now.contains(&COPY_CSS) && shown_now.contains(&COPY_SVG), "group with a child: {shown_now:?}");

    app.run("layer.hideLayers", json!({})).unwrap();
    let hidden = shown(&app);
    assert!(!hidden.contains(&COPY_CSS) && !hidden.contains(&COPY_SVG), "hidden group: {hidden:?}");

    app.run("layer.new.group", json!({"name": "Empty"})).unwrap();
    let empty = shown(&app);
    assert!(!empty.contains(&COPY_CSS) && !empty.contains(&COPY_SVG), "empty group: {empty:?}");
}

#[test]
fn several_layers_offer_what_acts_on_all_of_them() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    let red = app.session.active().unwrap().active_layer.unwrap().0;
    styled_layer(&mut app, "Blue");
    app.run("layer.select", json!({"layer": red, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(shown(&app), without(&[BLENDING, MASK_ALL, COPY_STYLE, COPY_CSS, COPY_SVG]));
    assert_eq!(label(&app, DELETE).as_deref(), Some("Delete Layers"));
}

#[test]
fn with_no_layer_selected_only_delete_hidden_layers_is_left() {
    let mut app = app();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().selected_layers().is_empty());
    assert_eq!(shown(&app), [DELETE_HIDDEN]);
}

/// The shortcut list names each entry once, whatever is selected.
#[test]
fn the_shortcut_list_has_every_entry_once() {
    let app = PhotocraftApp::new(Session::new(), crate::Services::default());
    let rows = shortcut_rows(&app);
    for id in ENTRIES {
        assert_eq!(rows.iter().filter_map(panel_row_command).filter(|c| c.id == id).count(), 1, "{id}");
    }
}

#[test]
fn a_clicked_entry_runs_the_layer_menu_command() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    crate::panels::panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    let before = app.session.active().unwrap().doc.layers.len();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let click = |h: &mut crate::layers_panel_nodes::H, at| {
        h.event(Event::PointerMoved(at));
        h.run_steps(4);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(12);
    };
    let button = h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(&mut h, button);
    let entry = crate::layers_panel_nodes::menu_item(&h, "Delete Hidden Layers").expect("the menu shows Delete Hidden Layers");
    click(&mut h, entry);
    // It asks first, as the Layer menu's entry does (#30494).
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), before, "nothing goes before the answer");
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.layers.len(), before - 1);
    assert!(doc.walk().iter().all(|(_, _, l)| l.visible), "the hidden layer is gone");
}
