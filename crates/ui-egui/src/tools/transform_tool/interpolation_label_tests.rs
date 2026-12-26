//! #17884: every ordinary Free Transform context paints its interpolation caption.

use crate::PhotocraftApp;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn interpolation_caption_is_visible_for_pixel_background_selection_and_type() {
    for context in ["pixel layer", "Background selection", "type layer"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        match context {
            "pixel layer" => {
                app.run("layer.new.layer", json!({})).unwrap();
                app.run("edit.fill", json!({"color": "#000000"})).unwrap();
            }
            "Background selection" => {
                app.run("select.rect", json!({"x": 20, "y": 20, "width": 80, "height": 40})).unwrap();
            }
            _ => {
                app.run("type.create", json!({"x": 10, "y": 60, "text": "AB", "size": 24})).unwrap();
            }
        }
        let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
        h.run_steps(6);
        assert!(h.state().ui.transform.is_some(), "{context}: Free Transform is open");
        let select = h.query_by_label("Interpolation").expect("the existing named interpolation selector").rect();
        let vertical = h.query_by_label("Vertical skew").expect("vertical skew before interpolation").rect();
        let mut texts = Vec::new();
        for shape in &h.output().shapes {
            painted_texts(&shape.shape, shape.clip_rect, shape.transform_after_tessellation, &mut texts);
        }
        let (label, bounds) = texts
            .iter()
            .find(|(text, bounds)| (text == "Interpolation" || text == "Interpolation:") && (bounds.center().y - select.center().y).abs() < 4.0)
            .expect("a painted interpolation caption, in addition to the selector's accessible name");
        assert!(vertical.right() <= bounds.left() && bounds.right() <= select.left() + 1.0, "{context}: skew, caption and select stay in order");
        if label == "Interpolation" {
            assert!(
                texts.iter().any(|(text, colon)| text.trim() == ":"
                    && colon.left() >= bounds.right() - 1.0
                    && colon.left() <= bounds.right() + 8.0
                    && (colon.center().y - bounds.center().y).abs() < 2.0),
                "{context}: the visible caption has the same colon as other bar fields"
            );
        }
    }
}

/// The same clip/transform composition as the pinned tessellator, retaining only wholly
/// visible text. A partly hidden caption (or its separate colon) is not acceptance evidence.
fn painted_texts(shape: &egui::Shape, clip: egui::Rect, transform: egui::emath::TSTransform, texts: &mut Vec<(String, egui::Rect)>) {
    if !clip.is_positive() || !transform.is_valid() {
        return;
    }
    match shape {
        egui::Shape::Text(text) => {
            let bounds = transform * text.visual_bounding_rect();
            if bounds.is_positive() && clip.contains_rect(bounds) {
                texts.push((text.galley.text().to_owned(), bounds));
            }
        }
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                painted_texts(shape, clip, transform, texts);
            }
        }
        egui::Shape::PaintChunk(shapes) => {
            for shape in shapes.iter() {
                painted_texts(&shape.shape, clip.intersect(transform * shape.clip_rect), transform * shape.transform_after_tessellation, texts);
            }
        }
        _ => {}
    }
}

fn caption_shape(painter: &egui::Painter) -> egui::Shape {
    let galley = painter.layout_no_wrap("Interpolation:".into(), egui::FontId::proportional(14.0), egui::Color32::WHITE);
    egui::Shape::galley(egui::pos2(20.0, 20.0), galley, egui::Color32::WHITE)
}

#[test]
fn painter_queued_fully_and_partly_clipped_captions_are_not_visible_evidence() {
    let ctx = egui::Context::default();
    let mut output = ctx.run_pass(Default::default(), |ctx| {
        let mut painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("caption clip control")));
        let shape = caption_shape(&painter);
        let bounds = shape.visual_bounding_rect();
        assert!(bounds.is_positive());
        let hidden = bounds.translate(egui::vec2(bounds.width() + 10.0, 0.0));
        let partial = egui::Rect::from_min_max(bounds.min, egui::pos2(bounds.center().x, bounds.max.y));
        for clip in [bounds.expand(1.0), hidden, partial] {
            painter.set_clip_rect(clip);
            painter.add(shape.clone());
        }
    });
    output.textures_delta.clear();
    assert_eq!(output.shapes.len(), 3, "the actual painter retains the hidden and partly clipped shapes");
    let mut texts = Vec::new();
    for shape in &output.shapes {
        painted_texts(&shape.shape, shape.clip_rect, shape.transform_after_tessellation, &mut texts);
    }
    assert_eq!(texts.len(), 1, "only the completely visible caption can satisfy the fixture");
    assert_eq!(texts[0].0, "Interpolation:");
}

#[test]
fn nested_paint_chunks_keep_parent_child_clips_and_post_tessellation_transforms() {
    use egui::emath::TSTransform;
    use egui::epaint::ClippedShape;
    let ctx = egui::Context::default();
    let mut expected = egui::Rect::NOTHING;
    let mut output = ctx.run_pass(Default::default(), |ctx| {
        let mut painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("nested caption clips")));
        let shape = caption_shape(&painter);
        let bounds = shape.visual_bounding_rect();
        let transform = TSTransform::new(egui::vec2(100.0, 50.0), 2.0);
        expected = transform * bounds;
        let partial = egui::Rect::from_min_max(bounds.min, egui::pos2(bounds.center().x, bounds.max.y));
        for (parent, child) in [(expected.expand(2.0), bounds.expand(1.0)), (transform * partial, bounds.expand(1.0)), (expected.expand(2.0), partial)] {
            let inner = egui::Shape::PaintChunk(vec![ClippedShape::new(child, egui::Shape::Vec(vec![shape.clone()]))].into());
            let mut outer = ClippedShape::new(expected.expand(2.0), inner);
            outer.transform_after_tessellation = transform;
            painter.set_clip_rect(parent);
            painter.add(egui::Shape::PaintChunk(vec![outer].into()));
        }
    });
    output.textures_delta.clear();
    assert_eq!(output.shapes.len(), 3);
    let mut texts = Vec::new();
    for shape in &output.shapes {
        painted_texts(&shape.shape, shape.clip_rect, shape.transform_after_tessellation, &mut texts);
    }
    assert_eq!(texts, [("Interpolation:".into(), expected)], "neither nesting nor scaling may discard a clip or its coordinate space");
}
