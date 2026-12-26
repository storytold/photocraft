//! #28977: a Vibrance layer's Properties are headed "Color and vibrance", and Use Legacy shares its row with White balance.

use craft::behavior::dock::Action;
use egui::{Key, Shape, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use crate::PhotocraftApp;

/// Whether `shape` paints exactly `wanted`: the header's kind is painted text with no node of its own.
fn paints(shape: &Shape, wanted: &str) -> bool {
    match shape {
        Shape::Text(text) => text.galley.text() == wanted,
        Shape::Vec(shapes) => shapes.iter().any(|shape| paints(shape, wanted)),
        Shape::PaintChunk(shapes) => shapes.iter().any(|clipped| paints(&clipped.shape, wanted)),
        _ => false,
    }
}

/// The app with a renamed Vibrance layer active, its Properties in a dock column `width` points wide (the dock keeps its own least width).
fn vibrance_properties(width: f32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut harness = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        // Without its panel shortcut, Tab only moves the focus.
        session.prefs.edit(|prefs| prefs.shortcuts.insert("window.togglePanels".into(), String::new()));
        session.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
        session.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
        session.execute("layer.setProps", json!({"name": "Sky"})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        let sizes = vec![Action::resize_group("properties".to_owned(), Some(560.0)), Action::resize_column("properties".to_owned(), width)];
        crate::panel_docking::apply(&mut app, sizes).unwrap();
        app
    });
    let ctx = harness.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
    crate::control::handle(harness.state_mut(), &ctx, &request);
    harness.run_steps(8);
    harness
}

#[test]
fn a_renamed_vibrance_layer_is_headed_color_and_vibrance() {
    let harness = vibrance_properties(380.0);
    assert!(harness.output().shapes.iter().any(|clipped| paints(&clipped.shape, "Color and vibrance")), "the header's kind");
}

#[test]
fn use_legacy_and_white_balance_share_a_row_in_tab_order() {
    let mut harness = vibrance_properties(380.0);
    let legacy = harness.get_by_label("Use Legacy").rect();
    let white_balance = harness.get_by_label("White balance").rect();
    assert!(white_balance.left() >= legacy.right(), "the button is right of the checkbox: {legacy:?} {white_balance:?}");
    assert!(white_balance.top() < legacy.bottom() && legacy.top() < white_balance.bottom(), "one row: {legacy:?} {white_balance:?}");

    harness.get_by_label("Use Legacy").focus();
    harness.run_steps(2);
    harness.key_press(Key::Tab);
    harness.run_steps(4);
    assert!(harness.get_by_label("White balance").accesskit_node().is_focused(), "Tab goes from Use Legacy to White balance");
}

#[test]
fn the_narrowest_column_cuts_off_neither_control() {
    let harness = vibrance_properties(100.0);
    let pane = crate::panel_docking::probe::group_rect(&harness, "properties").expect("the Properties panel shows");
    let legacy = harness.get_by_label("Use Legacy").rect();
    let white_balance = harness.get_by_label("White balance").rect();
    assert!(pane.contains_rect(legacy) && pane.contains_rect(white_balance), "{legacy:?} and {white_balance:?} inside {pane:?}");
    assert!(!legacy.shrink(0.5).intersects(white_balance), "no overlap: {legacy:?} {white_balance:?}");
}
