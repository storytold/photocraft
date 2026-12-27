//! #14915: the options bar shows how to reposition a Gradient Overlay.
use crate::PhotocraftApp;
use crate::dialogs::canvas_input::{self, DialogPick};
use crate::state::Tool;
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

fn app_with_tool(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(1.25).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.sync_views();
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    h
}

fn assert_move_hint(h: &Harness<'static, Box<PhotocraftApp>>, hint: &str) {
    assert!(h.query_by_label(hint).is_some(), "the active page describes its canvas drag");
    assert!(h.query_all_by_label("Move Tool").any(|node| node.rect().center().y < 80.0), "the Move icon appears in the options bar");
    assert!(h.query_by_label("Scroll All Windows").is_none(), "the Hand controls are replaced");
    assert!(h.query_all_by_label_contains("Auto-Select").next().is_none(), "the Move controls do not replace the hint");
}

#[test]
fn gradient_overlay_hint_replaces_the_hand_options() {
    const HINT: &str = "Click and drag to reposition the gradient.";
    let mut h = app_with_tool(Tool::Hand);
    assert!(h.query_by_label("Scroll All Windows").is_some());
    h.state_mut().run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    let id = super::open(h.state_mut(), Some("gradientOverlay")).unwrap();
    h.run_steps(8);
    assert_move_hint(&h, HINT);
    assert!(matches!(canvas_input::armed(h.state()), Some(DialogPick::GradientDrag)));

    super::tests::ok(h.state_mut(), id);
    h.run_steps(4);
    assert!(h.query_by_label(HINT).is_none());
    assert!(h.query_by_label("Scroll All Windows").is_some());
    assert_eq!(h.state().ui.tool, Tool::Hand, "the prior tool is preserved after OK");
}

#[test]
fn the_gradient_hint_needs_the_hand_tool_and_a_painted_layer() {
    let mut app = super::tests::app_with_layer(64);
    app.ui.tool = Tool::Hand;
    let id = super::open(&mut app, Some("gradientOverlay")).unwrap();
    assert_eq!(super::canvas_drag_hint(&app), None, "an empty layer paints no gradient to move");
    super::tests::cancel(&mut app, id);
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    super::open(&mut app, Some("gradientOverlay")).unwrap();
    assert!(super::canvas_drag_hint(&app).is_some());
    app.ui.tool = Tool::Move;
    assert_eq!(super::canvas_drag_hint(&app), None, "the Move tool keeps its own options");
}
