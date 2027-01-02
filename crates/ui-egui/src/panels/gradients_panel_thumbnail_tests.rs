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
    assert_eq!(h.state().ui.presets_ui.selected.get(GRADIENTS.id), Some(&gradient_item_key("Test", name)), "a top-level preset is keyed by its group");
    let mesh = h.output().shapes.iter().find_map(|shape| colored_mesh(&shape.shape, bounds)).expect("the visible preset paints its gradient");
    let painted = mesh.calc_bounds();
    assert!((painted.width() - painted.height()).abs() < 0.1, "panel thumbnails are square: {painted:?}");
}

/// Both Color Harmonies subgroups hold a `Harmony_01` with different colours; selecting the second subgroup's
/// copy must pick that copy (its qualified row key carries the subgroup), not the first by bare name.
#[test]
fn selecting_the_second_harmony_01_picks_the_color_harmonies_2_gradient() {
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.session.presets_mut().gradients.clear();
    app.run("gradient.presets.appendLegacy", json!({})).unwrap();
    let legacy = app.session.presets().gradients.last().expect("the legacy group");
    let first = legacy.subgroups[1].items[0].clone();
    let expected = legacy.subgroups[2].items[0].clone();
    assert_eq!((first.name.as_str(), expected.name.as_str()), ("Harmony_01", "Harmony_01"));
    assert_ne!(first.stops, expected.stops, "the two copies differ, so the pick is observable");

    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.gradients", json!({})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "gradients", "x": 400, "y": 60, "width": 360, "height": 700})).unwrap();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.window", json!({"panel": "gradients", "native": false})).unwrap();
    h.run_steps(6);
    // Open only the second subgroup, then click its first preset row.
    let subgroup = h
        .query_all_by_label_contains("Color Harmonies 2")
        .find(|n| n.accesskit_node().label().is_some_and(|l| l == "Color Harmonies 2"))
        .expect("the subgroup row");
    subgroup.click();
    h.run_steps(4);
    let mut rows: Vec<_> = h.query_all_by_label_contains("Harmony_01").collect();
    rows.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    let row = rows.last().expect("the second subgroup's Harmony_01 row is shown");
    row.click();
    h.run_steps(4);
    assert_eq!(h.state().session.presets().gradient.name, "Harmony_01");
    assert_eq!(h.state().session.presets().gradient.stops, expected.stops, "the Color Harmonies 2 copy was selected");
    assert_eq!(
        h.state().ui.presets_ui.selected.get(GRADIENTS.id).map(String::as_str),
        Some("Legacy Gradients\u{1f}Color Harmonies 2\u{1f}Harmony_01"),
        "the panel selection is the qualified key"
    );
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
