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

#[test]
fn layer_edges_follow_the_effect_outline_of_a_directly_selected_clear_shape() {
    use photocraft_color::blend::BlendMode;
    use photocraft_color::{Color, PixelFormat};
    use photocraft_doc::vector::{Path, ShapeLayer, Subpath};
    use photocraft_doc::{Effect, Fill, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
    use photocraft_raster::Surface;

    let mut app = app(8);
    let ctx = context(1.0);
    let mut shape = Layer::new(
        "Clear Shape",
        LayerContent::Shape(ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(50.0, 60.0), (150.0, 60.0), (150.0, 140.0), (50.0, 140.0)])]),
            fill: Some(Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 0.001))),
            cache: Some(Surface::new(PixelFormat::RGBA8)),
            ..Default::default()
        }),
    );
    let fx = |enabled: bool| {
        let mut common = FxCommon::new(BlendMode::Normal, 1.0);
        common.enabled = enabled;
        Effect::Stroke(StrokeFx {
            common,
            size: 4.0,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
            overprint: false,
            fill: Default::default(),
        })
    };
    shape.effects.items = vec![fx(true)];
    let id = shape.id;
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).layers.push(shape);

    app.run("layer.select", json!({"layer": id.0})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, DRect::new(50, 60, 150, 140));

    // Without an active effect nothing follows the outline, and the clear layer has no edges.
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap().effects.items = vec![fx(false)];
    assert!(super::transform_controls::layer_edges(&app, 0).is_none());
}

#[test]
fn layer_edges_of_a_curved_shape_with_an_effect_fit_its_pixels_not_its_handles() {
    use photocraft_color::blend::BlendMode;
    use photocraft_color::{Color, PixelFormat};
    use photocraft_doc::vector::{Knot, Path, ShapeLayer, Subpath};
    use photocraft_doc::{Effect, Fill, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
    use photocraft_geom::Point;
    use photocraft_raster::Surface;

    let mut app = app(8);
    let ctx = context(1.0);
    let painted = DRect::new(60, 70, 140, 130);
    let mut cache = Surface::new(PixelFormat::RGBA8);
    cache.fill_rect(painted, &[1.0, 0.0, 0.0, 1.0]);
    // Every knot's handles stick out far past the drawn curve, as a Pen tool path's can.
    let knot = |x: f64, y: f64, dx: f64, dy: f64| Knot::smooth(Point::new(x, y), Point::new(x - dx, y - dy), Point::new(x + dx, y + dy));
    let mut shape = Layer::new(
        "Curved Shape",
        LayerContent::Shape(ShapeLayer {
            path: Path::new(vec![Subpath {
                closed: true,
                knots: vec![knot(60.0, 70.0, 40.0, 40.0), knot(140.0, 70.0, 40.0, -40.0), knot(140.0, 130.0, -40.0, -40.0), knot(60.0, 130.0, -40.0, 40.0)],
                ..Default::default()
            }]),
            fill: Some(Fill::Solid(Color::rgb(1.0, 0.0, 0.0))),
            cache: Some(cache),
            ..Default::default()
        }),
    );
    shape.effects.items = vec![Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 4.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    })];
    assert!(!photocraft_compose::bounds::painted_bounds(shape.surface().unwrap()).is_empty());
    let id = shape.id;
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).layers.push(shape);

    app.run("layer.select", json!({"layer": id.0})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, painted);
}

#[test]
fn layer_edges_preserve_group_frame_stroke_shape_effects_and_shapeless_children() {
    use photocraft_color::blend::BlendMode;
    use photocraft_color::{Color, PixelFormat};
    use photocraft_doc::vector::{Path, ShapeLayer, ShapeStroke, StrokeAlign, Subpath, VectorMask};
    use photocraft_doc::{Effect, Fill, FxCommon, FxPaint, Layer, StrokeFx, StrokePosition};
    use photocraft_raster::Surface;

    let mut app = app(8);
    let ctx = context(1.0);
    let canvas = DRect::new(0, 0, 600, 400);

    // 1. Empty imported Photoshop Frame (`Group::frame_stroke` with `Layer::frame == None`).
    let mut frame = Layer::group("Imported Frame", vec![]);
    frame.vector_mask = Some(VectorMask::new(Path::new(vec![Subpath::polygon(&[(120.0, 80.0), (220.0, 80.0), (220.0, 160.0), (120.0, 160.0)])])));
    if let LayerContent::Group(g) = &mut frame.content {
        g.frame_stroke = Some(ShapeStroke { width: 4.0, align: StrokeAlign::Outside, paint: Fill::Solid(Color::rgb(0.0, 0.0, 1.0)), ..Default::default() });
    }
    let frame_expected = photocraft_compose::layer_bounds(&frame, canvas);
    assert!(!frame_expected.is_empty(), "empty stroked frame should have non-empty bounds");

    // 2. Group containing a cached shape with a transparent fill (empty `painted_bounds`) and a Stroke effect.
    let shape_rect = DRect::new(50, 60, 150, 140);
    let mut shape = Layer::new(
        "Transparent Shape",
        LayerContent::Shape(ShapeLayer {
            path: Path::new(vec![Subpath::polygon(&[(50.0, 60.0), (150.0, 60.0), (150.0, 140.0), (50.0, 140.0)])]),
            fill: Some(Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 0.0))),
            cache: Some(Surface::new(PixelFormat::RGBA8)),
            ..Default::default()
        }),
    );
    shape.effects.items = vec![Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 4.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Color(Color::rgb(1.0, 0.0, 0.0)),
        overprint: false,
        fill: Default::default(),
    })];
    assert!(photocraft_compose::bounds::painted_bounds(shape.surface().unwrap()).is_empty());
    let shape_group = Layer::group("Shape Group", vec![shape]);

    // 3. Group containing a shapeless raster child (Transparency Shapes Layer off + Color Overlay).
    let mut shapeless_child = Layer::new("Shapeless Raster", LayerContent::Raster(Surface::new(PixelFormat::RGBA8)));
    shapeless_child.advanced.transparency_shapes = false;
    shapeless_child.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), color: Color::rgb(1.0, 0.0, 0.0) }];
    let shapeless_child_id = shapeless_child.id;
    let shapeless_group = Layer::group("Shapeless Group", vec![shapeless_child]);

    let (frame_id, shape_group_id, shapeless_group_id) = (frame.id, shape_group.id, shapeless_group.id);
    {
        let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.layers.push(frame);
        doc.layers.push(shape_group);
        doc.layers.push(shapeless_group);
    }

    app.run("layer.select", json!({"layer": frame_id.0})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, frame_expected);

    app.run("layer.select", json!({"layer": shape_group_id.0})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, shape_rect);

    app.run("layer.select", json!({"layer": shapeless_group_id.0})).unwrap();
    assert_edges(&mut app, &ctx, 0, true, canvas);

    app.run("layer.select", json!({"layer": shapeless_child_id.0})).unwrap();
    assert!(super::transform_controls::layer_edges(&app, 0).is_none(), "an empty shapeless pixel layer has no Layer Edges");
}
