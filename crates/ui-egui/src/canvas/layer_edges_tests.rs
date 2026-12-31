//! Layer Edges must frame the pixels shown during a Move drag, rather than the last commit.

use super::*;
use serde_json::json;

const ORIGINAL: DRect = DRect::new(100, 100, 300, 260);

fn app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "depth": depth, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 160})).unwrap();
    app.run("edit.fill", json!({"color": "#e05030"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.view.show.layer_edges = true;
    app
}

/// After a canvas pass, the Layer Edges outline of document `idx`, in document units, is the `expected` rectangle.
/// The outline is the same path the canvas draws, so no view is needed to compare it.
fn assert_edges(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize, primary: bool, expected: DRect) {
    use craft::behavior::kurbo::Shape as _;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let view = View { zoom: 0.75, center: [300.0, 200.0], doc_size: [600, 400], pending: Vec::new(), ..Default::default() };
    let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        canvas_view(app, ui, super::document_display::CanvasHost::main(idx), rect, view.clone(), primary);
    });
    output.textures_delta.clear();
    let edges = super::transform_controls::layer_edges(app, idx).expect("Layer Edges show an outline");
    let bounds = edges.bounding_box();
    let want = [expected.x0, expected.y0, expected.x1, expected.y1].map(f64::from);
    let got = [bounds.x0, bounds.y0, bounds.x1, bounds.y1];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "Layer Edges {got:?}, expected {want:?}");
}

fn context(ppp: f32) -> egui::Context {
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::pro());
    ctx.set_pixels_per_point(ppp);
    ctx
}

#[test]
fn layer_edges_follow_live_move_then_release_and_undo() {
    let mut app = app(16);
    let ctx = context(2.0);
    app.ui.tool_options.move_show_transform = true;
    assert_edges(&mut app, &ctx, 0, true, ORIGINAL);
    let before = app.session.active().unwrap().history.past_len();
    tool_event(&mut app, ToolEvent::Down { x: 180.0, y: 180.0, pressure: 1.0 }, egui::Modifiers::NONE);
    for (x, y) in [(210.0, 160.0), (260.0, 220.0)] {
        tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
        assert_edges(&mut app, &ctx, 0, true, ORIGINAL.translate((x - 180.0) as i32, (y - 180.0) as i32));
        let st = app.session.active().unwrap();
        assert_eq!(st.history.past_len(), before, "preview must not add an undo step");
        assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds(), ORIGINAL);
    }
    tool_event(&mut app, ToolEvent::Up { x: 260.0, y: 220.0 }, egui::Modifiers::NONE);
    assert_edges(&mut app, &ctx, 0, true, ORIGINAL.translate(80, 40));
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, ORIGINAL);
}

#[test]
fn layer_edges_follow_the_displayed_document_in_secondary_views() {
    let mut app = app(8);
    let ctx = context(1.0);
    app.run("file.new", json!({"width": 600, "height": 400, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 160})).unwrap();
    app.run("edit.fill", json!({"color": "#3060e0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    // Layer Edges starts off in every new document (#18534); turn it on for the second document too.
    app.ui.view.show.layer_edges = true;
    tool_event(&mut app, ToolEvent::Down { x: 180.0, y: 180.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 260.0, y: 220.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert_edges(&mut app, &ctx, 1, false, ORIGINAL.translate(80, 40));
    assert_edges(&mut app, &ctx, 0, false, ORIGINAL);
}

#[test]
fn layer_edges_stay_with_unmoved_pixels_when_live_preview_is_disabled() {
    let mut app = app(8);
    let ctx = context(1.0);
    app.session.edit_prefs(|p| p.interface.show_bounding_box_when_dragging_layer = true);
    tool_event(&mut app, ToolEvent::Down { x: 180.0, y: 180.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 260.0, y: 220.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert_edges(&mut app, &ctx, 0, true, ORIGINAL);
    tool_event(&mut app, ToolEvent::Up { x: 260.0, y: 220.0 }, egui::Modifiers::NONE);
    assert_edges(&mut app, &ctx, 0, true, ORIGINAL.translate(80, 40));
}

#[test]
fn layer_edges_frame_only_the_visible_half_after_erasing() {
    let visible_half = DRect::new(200, 100, 300, 260);
    for depth in [8, 16, 32] {
        let mut app = app(depth);
        let ctx = context(1.0);
        let layer_id = app.session.active().unwrap().active_layer.unwrap();

        // Erase the left half; the Eraser clears alpha while leaving the stored RGB bytes.
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 160})).unwrap();
        app.run("paint.stroke", json!({"points": [[100, 180], [200, 180]], "size": 200, "hardness": 1.0, "erase": true})).unwrap();
        app.run("select.deselect", json!({})).unwrap();

        let surf = app.session.active().unwrap().doc.layer(layer_id).unwrap().surface().unwrap();
        let px = surf.rgba(120, 180);
        assert!(px[3] == 0.0 && px[0] > 0.0, "{depth}-bit: erased pixel keeps its colour: {px:?}");
        assert_eq!(photocraft_compose::bounds::content_bounds(surf), ORIGINAL, "{depth}-bit: byte-wise content bounds still include erased half");

        assert_edges(&mut app, &ctx, 0, true, visible_half);

        // Selecting a group containing the half-erased layer also outlines only the visible half.
        let group = app.run("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.select", json!({"layer": group})).unwrap();
        assert_edges(&mut app, &ctx, 0, true, visible_half);

        // Erasing the remaining half leaves no visible pixels, so Layer Edges draws nothing.
        app.run("layer.select", json!({"layer": layer_id.0})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 100, "width": 100, "height": 160})).unwrap();
        app.run("paint.stroke", json!({"points": [[200, 180], [300, 180]], "size": 200, "hardness": 1.0, "erase": true})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        assert!(super::transform_controls::layer_edges(&app, 0).is_none(), "{depth}-bit: fully erased layer has no Layer Edges");
    }
}
