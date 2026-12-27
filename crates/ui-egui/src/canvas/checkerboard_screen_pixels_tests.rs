use craft::ui::primitives::CheckerArea;
use craft::ui::style::StyleCx;
use egui::epaint::Shape;
use egui::{CornerRadius, Pos2, Rect, TextureId, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

/// Read the cell side from the canvas mesh. The checker texture holds two repeating cells across.
fn canvas_cell_side(shape: &Shape, texture: TextureId, pixels_per_point: f32) -> Option<f32> {
    match shape {
        Shape::Vec(shapes) => shapes.iter().find_map(|shape| canvas_cell_side(shape, texture, pixels_per_point)),
        Shape::PaintChunk(shapes) => shapes.iter().find_map(|clipped| canvas_cell_side(&clipped.shape, texture, pixels_per_point)),
        Shape::Mesh(mesh) if mesh.texture_id == texture => {
            let [left, right, ..] = mesh.vertices.as_slice() else { return None };
            let width = (right.pos.x - left.pos.x).abs() * pixels_per_point;
            let repeats = (right.uv.x - left.uv.x).abs();
            // Skip any matching texture drawn in a small thumbnail or swatch.
            (width > 100.0 && repeats > 0.0).then(|| width / (2.0 * repeats))
        }
        _ => None,
    }
}

#[test]
fn canvas_checkerboard_cells_keep_their_screen_pixel_size_at_fractional_dpi() {
    let pixels_per_point = 1.75;
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(pixels_per_point).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 160, "height": 120, "background": "transparent"})).unwrap();
        app.run("prefs.set", json!({"path": "transparencyAndGamut", "value": {"gridColors": "custom", "customLight": "#336699", "customDark": "#993311"}}))
            .unwrap();
        app
    });
    h.run_steps(6);
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(6);
    assert!((h.ctx.pixels_per_point() - pixels_per_point).abs() < 0.01);

    let checker = super::checkerboard(h.state()).expect("custom canvas grid");
    let area = CheckerArea::Rect(Rect::from_min_size(Pos2::ZERO, vec2(16.0, 16.0)), CornerRadius::ZERO);
    let Shape::Rect(sample) = StyleCx::with_root(&h.ctx, |cx| checker.shape(&h.ctx, cx.tokens, area, Pos2::ZERO)) else {
        panic!("expected a textured checker sample");
    };
    let texture = sample.brush.expect("checker texture").fill_texture_id;
    let painted =
        |h: &Harness<'_, Box<PhotocraftApp>>| h.output().shapes.iter().find_map(|clipped| canvas_cell_side(&clipped.shape, texture, pixels_per_point));

    for (setting, want) in [("small", 4.0), ("large", 16.0)] {
        h.state_mut().run("prefs.set", json!({"path": "transparencyAndGamut.gridSize", "value": setting})).unwrap();
        h.run_steps(4);
        let actual = painted(&h).expect("the transparent canvas has a checkerboard");
        assert!((actual - want).abs() < 0.05, "{setting} at {pixels_per_point} pixels per point: got {actual} screen pixels, expected {want}");
    }

    h.state_mut().run("prefs.set", json!({"path": "transparencyAndGamut.gridSize", "value": "none"})).unwrap();
    h.run_steps(4);
    assert!(painted(&h).is_none(), "turning the grid off removes the canvas checkerboard");
}

/// The GPU canvas measures each pixel from its checkerboard origin in `f32`: for a document corner billions of points off
/// screen, the origin moves to a light cell's corner near the middle of the view, on the same cells (#34342).
#[test]
fn gpu_checker_origin_lies_near_the_view_on_the_same_cells() {
    use craft::behavior::CanvasView;
    use craft::behavior::kurbo::Point;
    for degrees in [0.0, 30.0, 90.0, 217.0] {
        let mut view = CanvasView::new(Rect::from_min_size(Pos2::new(40.0, 30.0), vec2(900.0, 600.0)), Point::new(2.0e7, 1.0e7), 128.0);
        view.rotation = degrees;
        let cell = 8.0_f32;
        let o = super::checker_origin(&view, Point::ZERO, f64::from(cell));
        let step = 2.0 * cell;
        assert!(o.distance(view.rect.center()) <= step * std::f32::consts::SQRT_2, "{degrees}°: origin {o:?} is not near the view's middle");
        // On a corner of the corner cell's own pairs of cells: an even number of cells from it along each axis.
        let d = view.to_doc(o);
        let cell_doc = f64::from(cell) / view.zoom;
        for n in [d.x / cell_doc, d.y / cell_doc] {
            assert!((n - 2.0 * (n / 2.0).round()).abs() < 1e-3, "{degrees}°: origin {o:?} at document {d:?} is {n} cells from the corner");
        }
    }
}
