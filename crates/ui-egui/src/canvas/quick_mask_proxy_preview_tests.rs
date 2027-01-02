use egui::epaint::Shape;
use egui::{ImageData, Pos2, Rect, TextureId, vec2};
use serde_json::json;

use super::CanvasHost;
use crate::PhotocraftApp;

/// Whether `image` holds Quick Mask rubylith pixels (translucent red over the masked area).
fn has_rubylith(image: &egui::ColorImage) -> bool {
    image.pixels.iter().any(|p| p.r() > 80 && p.g() == 0 && p.b() == 0 && p.a() > 80 && p.a() < 200)
}

/// Collect bounding rects of all textured meshes painted by the canvas, keyed by `TextureId`.
fn collect_textured_meshes(shape: &Shape, out: &mut Vec<(TextureId, Rect)>) {
    match shape {
        Shape::Vec(shapes) => {
            for s in shapes {
                collect_textured_meshes(s, out);
            }
        }
        Shape::PaintChunk(shapes) => {
            for clipped in shapes.iter() {
                collect_textured_meshes(&clipped.shape, out);
            }
        }
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && !mesh.vertices.is_empty() => {
            let mut bounds = Rect::NOTHING;
            for v in &mesh.vertices {
                bounds.extend_with(v.pos);
            }
            out.push((mesh.texture_id, bounds));
        }
        _ => {}
    }
}

/// Record any texture uploaded with Quick Mask rubylith pixels in `output`.
fn rubylith_texture(output: &egui::FullOutput, current: Option<TextureId>) -> Option<TextureId> {
    output
        .textures_delta
        .set
        .iter()
        .find_map(|(id, deltas)| deltas.iter().any(|delta| matches!(&delta.image, ImageData::Color(image) if has_rubylith(image))).then_some(*id))
        .or(current)
}

/// #33055: Pressing Q (Quick Mask) then Ctrl+L (Levels) on a document whose live preview runs on a
/// reduced proxy (factor k > 1) must still draw the red Quick Mask overlay (and the CPU composite)
/// across the full document area on screen, not shrunk to 1/k in the top-left corner.
#[test]
fn quick_mask_levels_proxy_preview_covers_full_document() {
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, crate::theme::AppTheme::pro());
    let mut app = PhotocraftApp::with_context(ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.preview_test_area_multiplier = 2000;
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 300, "y": 0, "width": 300, "height": 400})).unwrap();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    app.sync_views();

    let rect = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let draw = |app: &mut PhotocraftApp, overlay_tex: &mut Option<TextureId>| -> Vec<(TextureId, Rect)> {
        let view = app.ui.views[0].clone();
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            super::super::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
        });
        *overlay_tex = rubylith_texture(&output, *overlay_tex);
        output.textures_delta.clear();
        let mut meshes = Vec::new();
        for clipped in &output.shapes {
            collect_textured_meshes(&clipped.shape, &mut meshes);
        }
        meshes
    };

    let mut overlay_tex = None;
    // Let the first pass finish its initial fit, then zoom out so the proxy factor exceeds 1.
    let _ = draw(&mut app, &mut overlay_tex);
    app.ui.views[0].zoom = 0.25;
    let before_meshes = draw(&mut app, &mut overlay_tex);
    let before_tex = overlay_tex.expect("Quick Mask overlay texture before Levels");
    let before_rect = before_meshes.iter().find(|(id, _)| *id == before_tex).map(|(_, r)| *r).expect("Quick Mask overlay mesh before Levels");
    assert!(before_rect.width() > 100.0 && before_rect.height() > 50.0, "expected full document mesh before Levels, got {before_rect:?}");

    // Open Levels (Ctrl+L) while Quick Mask is active; its live preview runs on a proxy (k > 1).
    crate::adjust_dialog::open(&mut app, "image.adjustments.levels").unwrap();
    let mut after_meshes = Vec::new();
    for _ in 0..2 {
        after_meshes = draw(&mut app, &mut overlay_tex);
    }

    let preview = app.filter_preview.as_ref().expect("Levels preview active in Quick Mask");
    assert!(preview.key.k > 1, "test must exercise a reduced proxy preview (k={})", preview.key.k);
    assert!(preview.result.is_some(), "Levels preview computed a result");

    let after_tex = overlay_tex.expect("Quick Mask overlay texture during Levels");
    let after_rect = after_meshes.iter().find(|(id, _)| *id == after_tex).map(|(_, r)| *r).expect("Quick Mask overlay mesh during Levels");
    assert!(
        (after_rect.width() - before_rect.width()).abs() < 2.0 && (after_rect.height() - before_rect.height()).abs() < 2.0,
        "Quick Mask overlay during proxy Levels preview (k={}) must cover the full document ({before_rect:?}), got {after_rect:?}",
        preview.key.k
    );
    assert!(
        (after_rect.min.x - before_rect.min.x).abs() < 2.0 && (after_rect.min.y - before_rect.min.y).abs() < 2.0,
        "Quick Mask overlay origin must stay aligned with the document ({before_rect:?}), got {after_rect:?}"
    );
    // The CPU composite mesh underneath must also cover the full document, not 1/k.
    let composites: Vec<&(TextureId, Rect)> = after_meshes.iter().filter(|(id, _)| *id != after_tex).collect();
    assert!(!composites.is_empty(), "expected a CPU composite mesh besides the Quick Mask overlay during proxy Levels preview, got {after_meshes:?}");
    for (id, r) in composites {
        assert!(
            (r.width() - before_rect.width()).abs() < 2.0 && (r.height() - before_rect.height()).abs() < 2.0,
            "canvas texture {id:?} during proxy Levels preview (k={}) must cover the full document ({before_rect:?}), got {r:?}",
            preview.key.k
        );
        assert!(
            (r.min.x - before_rect.min.x).abs() < 2.0 && (r.min.y - before_rect.min.y).abs() < 2.0,
            "canvas texture {id:?} origin during proxy Levels preview must stay aligned with the document ({before_rect:?}), got {r:?}"
        );
    }
}
