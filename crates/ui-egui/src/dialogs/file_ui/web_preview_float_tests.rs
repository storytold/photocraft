//! #30828 review: with a floating piece that moves a layer-based slice, Save for Web's Original pane shows the
//! document the export writes (the piece dropped), the same one its slice outlines and numbers come from.

use std::sync::Arc;

use super::tests::app;
use super::*;

/// The pictures uploaded since the last pass, at the document's size (120 x 80).
fn uploaded(app: &mut PhotocraftApp) -> Vec<Arc<egui::ColorImage>> {
    let ctx = app.ctx().clone();
    let mut delta = ctx.run_ui(Default::default(), |_| {}).textures_delta;
    let set = std::mem::take(&mut delta.set);
    delta.clear();
    set.into_values()
        .flatten()
        .filter_map(|delta| match delta.image {
            egui::ImageData::Color(image) if image.size == [120, 80] => Some(image),
            _ => None,
        })
        .collect()
}

#[test]
fn the_original_pane_shows_the_floating_piece_dropped() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "art"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    app.run("select.float", json!({"dx": 50})).unwrap();
    assert!(app.session.active().unwrap().floating.is_some());
    // Drop what the setup uploaded.
    uploaded(&mut app);

    open_web(&mut app).expect("an open document");
    let images = uploaded(&mut app);
    assert_eq!(images.len(), 1, "the Original pane's picture");
    let at = |x: usize, y: usize| images[0].pixels[y * 120 + x];
    assert_eq!(at(70, 20), egui::Color32::from_rgb(255, 0, 0), "the piece where it was dropped");
    assert_eq!(at(20, 20), egui::Color32::WHITE, "the place it left");
}
