//! #17726: the Gradients panel grid paints square diagonal thumbnails. The mesh itself is tested with
//! `GradientRamp::diagonal_mesh` in craft-libs (`crates/color-ui/tests/it/gradient_bar.rs`).

use egui::{Mesh, Rect};

use super::*;

#[test]
fn the_gradients_panel_renders_square_cells_and_keeps_named_selection() {
    use egui_kittest::kittest::Queryable;

    let name = "Diagonal panel test";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.session.presets_mut().gradients.clear();
    app.run("gradient.presets.new", json!({"name": name, "group": "Test", "stops": [[0.0, "#ff0000"], [1.0, "#0000ff"]]})).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.gradients", json!({})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "gradients", "x": 400, "y": 140, "width": 360, "height": 400})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "gradients", "native": false})).unwrap();
    h.run_steps(6);
    let row = h.query_by_label_contains(name).expect("the gradient retains its accessible preset name");
    let bounds = row.rect();
    row.click();
    h.run_steps(4);
    assert_eq!(h.state().ui.presets_ui.selected.get(GRADIENTS.id).map(String::as_str), Some(name));
    let mesh = h.output().shapes.iter().find_map(|shape| colored_mesh(&shape.shape, bounds)).expect("the visible preset paints its gradient");
    let painted = mesh.calc_bounds();
    assert!((painted.width() - painted.height()).abs() < 0.1, "panel thumbnails are square: {painted:?}");
}

fn colored_mesh(shape: &egui::Shape, row: Rect) -> Option<&Mesh> {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| colored_mesh(shape, row)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|shape| colored_mesh(&shape.shape, row)),
        egui::Shape::Mesh(mesh)
            if row.contains(mesh.calc_bounds().center())
                && mesh.vertices.iter().any(|v| v.color == Color32::RED)
                && mesh.vertices.iter().any(|v| v.color == Color32::BLUE) =>
        {
            Some(mesh)
        }
        _ => None,
    }
}
