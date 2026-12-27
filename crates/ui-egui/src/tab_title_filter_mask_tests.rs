//! #28512: the document tab says "Filter Mask" while a smart filter mask is the target, and names no
//! layer while several are selected.

use egui::Modifiers;
use serde_json::json;

use super::tab_title_at;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// A document named "oracle" with the smart object "SO", which has a blur. Returns its id.
fn app(depth: u8) -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle", "depth": depth, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "SO"})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app.run("layer.renameLayer", json!({"name": "SO"})).unwrap();
    app.sync_views();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    (app, id)
}

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn a_targeted_filter_mask_is_named_with_the_documents_depth() {
    for depth in [8, 16] {
        let (mut app, id) = app(depth);
        app.ui.filter_mask_target = Some(id);
        assert_eq!(title(&app), format!("oracle @ 100% (SO, Filter Mask/{depth})"));
        app.ui.filter_mask_target = None;
        assert_eq!(title(&app), format!("oracle @ 100% (SO, RGB/{depth})"), "the smart object again");
    }
}

#[test]
fn a_32_bit_document_keeps_the_layers_title_over_a_targeted_filter_mask() {
    let (mut app, id) = app(32);
    app.ui.filter_mask_target = Some(id);
    assert!(app.filter_mask_targeted());
    assert_eq!(title(&app), "oracle @ 100% (SO, RGB/32*)");
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    app.ui.filter_mask_target = Some(id);
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert!(app.filter_mask_targeted());
    assert_eq!(title(&app), "oracle @ 100% (SO, RGB/32*)", "two layers keep today's title with the filter mask targeted");
}

#[test]
fn a_pending_crop_keeps_its_title_over_a_targeted_filter_mask() {
    let (mut app, id) = app(8);
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Crop;
    app.ui.filter_mask_target = Some(id);
    for event in [
        ToolEvent::Down { x: 4.0, y: 4.0, pressure: 1.0 },
        ToolEvent::Move { x: 16.0, y: 12.0, pressure: 1.0 },
        ToolEvent::Move { x: 28.0, y: 24.0, pressure: 1.0 },
        ToolEvent::Up { x: 28.0, y: 24.0 },
    ] {
        tool_event(&mut app, event, Modifiers::NONE);
    }
    assert!(crate::crop_ui::pending(&app) && app.filter_mask_targeted());
    assert_eq!(title(&app), "oracle @ 100% (Crop Preview, RGB/8)");
}

#[test]
fn several_selected_layers_name_none_unless_a_mask_or_channel_is_the_target() {
    let (mut app, id) = app(8);
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert!(title(&app).ends_with(", Red/8)"), "{}", title(&app));
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let background = app.session.active().unwrap().doc.layers[0].id.0;
    app.run("layer.select", json!({"layer": background, "mode": "add"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "nor the Background");
}
