//! Layers panel menu: Ungroup, Quick Export, Export As, Merge, Merge Visible, clipping (#18480).

use craft::ui::menu::PanelRow;
use photocraft_engine::Session;
use serde_json::json;

use super::panel_rows;
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app
}

fn ids(app: &PhotocraftApp) -> Vec<Option<String>> {
    panel_rows(app)
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Command(c) => Some(Some(c.id.clone())),
            PanelRow::Separator => Some(None),
            _ => None,
        })
        .collect()
}

fn has(app: &PhotocraftApp, id: &str) -> bool {
    ids(app).iter().flatten().any(|x| x == id)
}

#[test]
fn a_group_offers_ungroup_and_merge_group_path() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    assert!(has(&app, "layer.ungroupLayers"));
    assert!(has(&app, "layer.mergeLayers"));
    assert!(has(&app, "layer.mergeVisible"));
    assert!(has(&app, "layer.createClippingMask"));
}

#[test]
fn exports_are_offered_except_on_an_adjustment_layer() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    assert!(has(&app, "layer.quickExportAsPng"));
    assert!(has(&app, "layer.exportAs"));
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(!has(&app, "layer.quickExportAsPng"));
    assert!(!has(&app, "layer.exportAs"));
}

#[test]
fn a_clipped_layer_offers_release_clipping_mask() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Base"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Clip"})).unwrap();
    app.run("layer.createClippingMask", json!({})).unwrap();
    assert!(has(&app, "layer.releaseClippingMask"));
    assert!(!has(&app, "layer.createClippingMask"));
}
