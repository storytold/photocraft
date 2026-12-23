//! #17796: in Quick Mask the active layer's row in the Layers panel is tinted with the Quick Mask overlay colour (red
//! by default), also with a layer mask on that layer; out of Quick Mask the row looks as before. Several selected
//! layers were not measured and keep the plain selection fill.

use egui::{Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::QUICK_MASK;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The panel's width: a row's fill spans it, a thumbnail or a glyph does not.
const WIDTH: f32 = 360.0;

/// A white 200 x 100 document with a selection and a pixel layer "Layer 1" above the Background, its Layers panel shown.
fn harness(mask: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    if mask {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(WIDTH, 480.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::layers(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    h
}

fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| flatten(s, out)),
        Shape::PaintChunk(chunk) => chunk.iter().for_each(|clipped| flatten(&clipped.shape, out)),
        other => out.push(other.clone()),
    }
}

/// The fills painted across the row named `name`: a rect or a one-colour untextured mesh at least half the panel wide
/// whose bounds hold the row's centre (the row's own fill, not a thumbnail, a glyph or the eye).
fn row_fills(h: &mut H, name: &str) -> Vec<egui::Color32> {
    h.run_steps(6);
    let at = h.get_all_by_label(name).map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).expect(name).center();
    let mut shapes = Vec::new();
    h.output().shapes.iter().for_each(|clipped| flatten(&clipped.shape, &mut shapes));
    let wide = |w: f32| w >= WIDTH * 0.5;
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if wide(rect.rect.width()) && rect.rect.contains(at) && rect.fill.a() > 0 => Some(rect.fill),
            Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => {
                let bounds = mesh.calc_bounds();
                let first = mesh.vertices.first()?.color;
                (wide(bounds.width()) && bounds.contains(at) && first.a() > 0 && mesh.vertices.iter().all(|v| v.color == first)).then_some(first)
            }
            _ => None,
        })
        .collect()
}

/// How far the reddest fill's red channel stands above its green and blue.
fn redness(fills: &[egui::Color32]) -> i32 {
    fills
        .iter()
        .map(|fill| {
            let [r, g, b, _] = fill.to_srgba_unmultiplied();
            i32::from(r) - i32::from(g.max(b))
        })
        .max()
        .unwrap_or(i32::MIN)
}

#[test]
fn in_quick_mask_the_active_row_takes_the_overlay_red_and_leaves_it_on_exit() {
    let mut h = harness(false);
    let before = row_fills(&mut h, "Layer 1");
    let background = row_fills(&mut h, "Background");
    assert!(!before.is_empty(), "the active row paints a selection fill");
    h.state_mut().run(QUICK_MASK, json!({})).unwrap();
    let inside = row_fills(&mut h, "Layer 1");
    assert_ne!(inside, before, "Quick Mask changes the active row's fill");
    assert!(redness(&inside) > redness(&before) + 32, "the active row leans to the overlay red: {inside:?} against {before:?}");
    assert_eq!(row_fills(&mut h, "Background"), background, "a row that is not active keeps its look");
    h.state_mut().run(QUICK_MASK, json!({})).unwrap();
    assert_eq!(row_fills(&mut h, "Layer 1"), before, "out of Quick Mask the row looks as before");
}

#[test]
fn the_tint_shows_with_a_layer_mask_on_the_active_layer() {
    let mut h = harness(true);
    let before = row_fills(&mut h, "Layer 1");
    h.state_mut().run(QUICK_MASK, json!({})).unwrap();
    let inside = row_fills(&mut h, "Layer 1");
    assert!(redness(&inside) > redness(&before) + 32, "the masked layer's row leans to the overlay red: {inside:?} against {before:?}");
}

#[test]
fn with_several_layers_selected_the_rows_keep_the_selection_fill() {
    let mut h = harness(false);
    let background = h.state().session.active().unwrap().doc.layers[0].id;
    h.state_mut().run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    let before = row_fills(&mut h, "Layer 1");
    h.state_mut().run(QUICK_MASK, json!({})).unwrap();
    assert_eq!(row_fills(&mut h, "Layer 1"), before, "several selected layers: not measured, no tint");
}
