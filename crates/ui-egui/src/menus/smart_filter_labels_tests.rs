//! Layer > Smart Filter names the next action, including after a history or layer change (#30606).

use serde_json::json;

use super::*;

const FILTERS: &str = "layer.smartFilter.disableSmartFilters";
const MASK: &str = "layer.smartFilter.disableFilterMask";

fn labels(app: &mut PhotocraftApp, filters: &str, mask: &str, has_mask: bool) {
    let ctx = app.ctx().clone();
    let rows = model(app, &ctx).rows();
    assert_eq!(row(rows, FILTERS).unwrap().label, filters);
    let item = row(rows, MASK).unwrap();
    assert_eq!(item.label, mask);
    assert_eq!(item.enabled, has_mask);
}

#[test]
fn the_two_toggles_follow_the_active_layer_independently() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let smart = app.session.active().unwrap().active_layer.unwrap().0;
    // The first filter brings a white mask; delete it to start without one.
    labels(&mut app, "Disable Smart Filters", "Disable Filter Mask", true);
    app.run("layer.smartFilter.deleteFilterMask", json!({})).unwrap();
    labels(&mut app, "Disable Smart Filters", "Disable Filter Mask", false);
    app.run("layer.smartFilter.addFilterMask", json!({})).unwrap();
    labels(&mut app, "Disable Smart Filters", "Disable Filter Mask", true);
    app.run(MASK, json!({})).unwrap();
    labels(&mut app, "Disable Smart Filters", "Enable Filter Mask", true);
    app.run(FILTERS, json!({})).unwrap();
    labels(&mut app, "Enable Smart Filters", "Enable Filter Mask", true);
    app.run("edit.undo", json!({})).unwrap();
    labels(&mut app, "Disable Smart Filters", "Enable Filter Mask", true);
    app.run("edit.redo", json!({})).unwrap();
    labels(&mut app, "Enable Smart Filters", "Enable Filter Mask", true);
    app.run("layer.new.layer", json!({})).unwrap();
    labels(&mut app, "Disable Smart Filters", "Disable Filter Mask", false);
    app.run("layer.select", json!({"layer": smart})).unwrap();
    labels(&mut app, "Enable Smart Filters", "Enable Filter Mask", true);
}
