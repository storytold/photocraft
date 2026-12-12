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
            painted_texts(&shape.shape, &mut texts);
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

fn painted_texts(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
    match shape {
        egui::Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.visual_bounding_rect())),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                painted_texts(shape, texts);
            }
        }
        egui::Shape::PaintChunk(shapes) => {
            for shape in shapes.iter() {
                painted_texts(&shape.shape, texts);
            }
        }
        _ => {}
    }
}
