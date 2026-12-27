//! #25952: Preferences › Interface › Show Simplified Right Click And Flyout Menus. On (the default), a plain pixel
//! layer's row menu and the Layers panel menu list the measured short set of entries; off, and for every layer that was
//! not measured, the full menus.

use craft::layers::ui::panel::{LayersPanelCommands, MenuTarget};
use craft::layers::ui::tree::{LayerRowKey, LayerTree as _};
use craft::ui::contract::Entry;
use craft::ui::menu::PanelRow;
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::{self, PhotoLayers, row_menu};
use crate::panels::panel_docking::panel_row_command;
use crate::panels::registry;

const KEY: &str = "interface.simplifiedLayerMenus";

/// The measured block, `None` a separator, without the entries PhotoCraft has no command for, and with AI Blend into
/// Scene, its command for the reference's Harmonize (#19634).
const SHORT: [Option<&str>; 31] = [
    Some("New Layer…"),
    Some("New Group…"),
    Some("Duplicate Layer…"),
    Some("Delete Layer"),
    None,
    Some("Quick Export as PNG"),
    Some("Export As…"),
    None,
    Some("Merge Down"),
    Some("Merge Visible"),
    Some("Flatten Image"),
    None,
    Some("Lock Layers…"),
    Some("Rename Layer…"),
    Some("Hide Layers"),
    None,
    Some("Blending Options…"),
    Some("AI Blend into Scene"),
    None,
    Some("New Group from Layers…"),
    Some("Frame from Layers…"),
    None,
    Some("New Artboard…"),
    Some("Artboard from Layers…"),
    None,
    Some("Convert to Smart Object"),
    Some("Mask All Objects"),
    None,
    Some("Create Clipping Mask"),
    None,
    Some("Copy CSS"),
];

/// A document with a white Background and the painted pixel layer "Ink" above it, "Ink" active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    crate::layers_panel_nodes::painted_layer(&mut app, "Ink");
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn set(app: &mut PhotocraftApp, on: bool) {
    app.run("prefs.set", json!({"path": KEY, "value": on})).unwrap();
}

fn target(id: LayerId, on_selection: bool) -> MenuTarget<LayerId> {
    let mut target = MenuTarget::new(Some(LayerRowKey::Layer(id)));
    target.on_selection = on_selection;
    target
}

fn tree(app: &PhotocraftApp) -> PhotoLayers {
    PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None)
}

/// The labels of the active layer's row menu; a separator is `None`.
fn row_labels(app: &PhotocraftApp, on_selection: bool) -> Vec<Option<String>> {
    let entries: Vec<Entry<String>> = row_menu(app, &tree(app), &target(active(app), on_selection));
    entries.iter().map(|e| (!e.is_separator()).then(|| e.label().as_str().to_string())).collect()
}

fn flyout(app: &PhotocraftApp) -> Vec<PanelRow> {
    (registry::entry("layers").unwrap().rows)(app)
}

/// The label each flyout row shows, by the row's own label or its command's.
fn flyout_labels(app: &PhotocraftApp) -> Vec<Option<String>> {
    flyout(app)
        .iter()
        .map(|row| match row {
            PanelRow::Separator => None,
            PanelRow::Labelled(label, _) | PanelRow::Submenu(label, _) => Some(label.as_str().to_string()),
            row => Some(craft::ui::runtime::commands::resolve(app.ctx(), panel_row_command(row).unwrap().clone()).label.to_string()),
        })
        .collect()
}

fn short_block() -> Vec<Option<String>> {
    SHORT.into_iter().chain([Some("Copy SVG")]).map(|e| e.map(str::to_string)).collect()
}

fn runs(app: &PhotocraftApp, id: &str) -> bool {
    flyout(app).iter().filter_map(panel_row_command).any(|c| c.id == id)
}

#[test]
fn a_pixel_layers_row_and_the_flyout_list_the_short_block_by_default() {
    let app = app();
    let labels = row_labels(&app, false);
    let (last, block) = labels.split_last().unwrap();
    assert_eq!(block, short_block());
    assert_eq!(*last, None, "a separator sets the panel's colour submenu off");
    let color = tree(&app).label_color_menu_title(&target(active(&app), false));
    assert_eq!(color.map(|l| l.as_str().to_string()).as_deref(), Some("Color"), "the colour submenu's title in the short menu");

    let labels = flyout_labels(&app);
    let (block, rest) = labels.split_at(short_block().len());
    assert_eq!(block, short_block());
    assert_eq!(rest.len(), 3, "a separator, Filter Options and Panel Options…: {rest:?}");
    assert_eq!(rest[0], None);
    assert!(matches!(flyout(&app).last(), Some(PanelRow::Command(c)) if *c == LayersPanelCommands::PanelOptions.into()));
}

#[test]
fn off_brings_back_the_full_menus_at_once() {
    let mut app = app();
    let st = |app: &PhotocraftApp| {
        let model = layers_tree::model(app, app.session.active_tracked().unwrap(), &Default::default(), false, None);
        let tree = (*model).as_ref().unwrap();
        row_menu(app, tree, &target(active(app), false)).iter().any(|e| e.value().is_some_and(|v| v == "layer.layerMask.revealAll"))
    };
    let collapse = |app: &PhotocraftApp| flyout(app).iter().any(|row| panel_row_command(row).is_some_and(|c| *c == LayersPanelCommands::CollapseAll.into()));
    assert!(!st(&app) && !collapse(&app), "the short menus have neither Add Layer Mask nor Collapse All Groups");
    set(&mut app, false);
    assert!(st(&app) && collapse(&app), "the panel's kept model follows the option");
    assert_eq!(app.run("prefs.get", json!({"path": KEY})).unwrap(), json!(false));
    set(&mut app, true);
    assert!(!st(&app) && !collapse(&app));
}

/// What was not measured shows the same menus with the option on and off.
#[test]
fn other_layers_keep_the_full_menus() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, bool, Setup); 7] = [
        ("Background", false, |app| {
            let background = app.session.active().unwrap().doc.background().unwrap().id;
            app.run("layer.select", json!({"layer": background.0, "mode": "replace"})).unwrap();
        }),
        ("type", false, |app| drop(app.run("type.create", json!({"text": "Hi", "x": 4, "y": 12})).unwrap())),
        ("shape", false, |app| drop(app.run("shape.create", json!({"kind": "rect", "rect": [2, 2, 10, 8]})).unwrap())),
        ("group", false, |app| drop(app.run("layer.groupLayers", json!({"name": "G"})).unwrap())),
        ("masked", false, |app| drop(app.run("layer.layerMask.revealAll", json!({})).unwrap())),
        ("styled", false, |app| drop(app.run("layer.layerStyle.stroke", json!({})).unwrap())),
        ("several", true, |app| {
            let first = active(app);
            app.run("layer.new.layer", json!({"name": "Two"})).unwrap();
            app.run("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
        }),
    ];
    for (case, on_selection, setup) in cases {
        let mut app = app();
        setup(&mut app);
        let shown = |app: &PhotocraftApp| (row_labels(app, on_selection), flyout_labels(app));
        let on = shown(&app);
        set(&mut app, false);
        assert_eq!(on, shown(&app), "{case}");
    }
}

/// Rows that follow the layer: a hidden layer offers Show Layers, a clipped one Release Clipping Mask, and the flyout
/// greys what cannot run.
#[test]
fn the_short_menus_follow_the_layers_state() {
    let mut app = app();
    crate::layers_panel_nodes::painted_layer(&mut app, "Clip");
    app.run("layer.createClippingMask", json!({})).unwrap();
    assert!(runs(&app, "layer.releaseClippingMask") && !runs(&app, "layer.createClippingMask"));
    assert!(row_labels(&app, false).contains(&Some("Release Clipping Mask".to_string())));

    app.run("layer.hideLayers", json!({})).unwrap();
    assert!(runs(&app, "layer.showLayers") && !runs(&app, "layer.hideLayers"));
    assert!(row_labels(&app, false).contains(&Some("Show Layers".to_string())));

    // A locked layer keeps the short menu and greys Convert to Smart Object and Delete Layer as the Layer menu does.
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let convert = "layer.smartObjects.convertToSmartObject";
    let states = crate::panels::layers_panel_ui::command_states(&app);
    let live = |id: &str| states.iter().find(|(c, _)| c.id == id).map(|(_, state)| state.is_enabled());
    assert_eq!((live(convert), live("layer.delete")), (Some(false), Some(false)));
}

/// Keyboard Shortcuts lists every command the short panel menu shows, so each can take a key there.
#[test]
fn the_shortcut_list_has_every_row_of_the_short_menu() {
    let app = app();
    let listed = crate::panels::layers_panel_ui::shortcut_rows(&app);
    let listed: Vec<_> = listed.iter().filter_map(panel_row_command).collect();
    let missing: Vec<_> = flyout(&app).iter().filter_map(panel_row_command).filter(|c| !listed.contains(c)).cloned().collect();
    assert!(missing.is_empty(), "{missing:?}");
}
