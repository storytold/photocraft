//! #30828 review: with a floating piece, Save for Web's Original pane and export palette come from the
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

/// The palette an indexed export writes comes from the same dropped document as the preview: a half-opaque red piece
/// dropped onto blue makes a purple the document before the drop does not have.
#[test]
fn the_export_palette_holds_a_colour_the_dropped_piece_makes() {
    let mut app = app();
    app.run("select.rect", json!({"x": 60, "y": 0, "width": 60, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("layer.new.layer", json!({"name": "art"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    app.run("select.float", json!({"dx": 55})).unwrap();
    assert!(app.session.active().unwrap().floating.is_some());

    let mut p = json!({"format": "gif", "palette": "exact", "colors": 256, "dither": "none", "transparency": false});
    web_preview::prepare_table(&app, &mut p).unwrap();
    let table: Vec<[u8; 3]> = p["colorTable"].as_array().unwrap().iter().filter_map(|c| c.as_str().and_then(super::web::parse_hex)).collect();
    assert!(table.iter().any(|&[r, g, b]| r > 60 && b > 60 && g < 40), "the purple of the dropped piece: {table:?}");
    assert!(app.session.active().unwrap().floating.is_some(), "the piece still floats");
}

/// A floating piece without any layer-based slice: the Original pane still shows it dropped, as the export writes it.
#[test]
fn the_original_pane_shows_the_piece_dropped_without_a_layer_slice() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "art"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.float", json!({"dx": 50})).unwrap();
    assert!(app.session.active().unwrap().floating.is_some());
    assert!(app.session.active().unwrap().doc.slices.list.is_empty());
    uploaded(&mut app);

    open_web(&mut app).expect("an open document");
    let images = uploaded(&mut app);
    assert_eq!(images.len(), 1, "the Original pane's picture");
    let at = |x: usize, y: usize| images[0].pixels[y * 120 + x];
    assert_eq!(at(70, 20), egui::Color32::from_rgb(255, 0, 0), "the piece where it was dropped");
    assert_eq!(at(20, 20), egui::Color32::WHITE, "the place it left");
}
