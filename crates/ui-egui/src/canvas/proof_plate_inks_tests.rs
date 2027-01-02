//! #32401: the canvas draws the plate preview of a CMYK document from its inks, in place of the composite.

use craft::ui::canvas::{PixelRect, RasterSource};
use egui::{Color32, ColorImage};
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use super::display::BakedChecker;
use super::raster_source::OverlayPrep;
use crate::PhotocraftApp;

/// The document's first pixel in the plate preview, and the revision of its picture; `None` while the composite shows.
fn plate(app: &mut PhotocraftApp) -> Option<(Color32, craft::ui::primitives::Revision)> {
    let ctx = app.ctx().clone();
    let source = OverlayPrep::new(app, &ctx, 0, None, None)?.source(app);
    if !source.replaces_composite() {
        return None;
    }
    let mut out = ColorImage::filled([1, 1], Color32::TRANSPARENT);
    source.read(PixelRect::new(0, 0, 1, 1), 1, &mut out);
    Some((out.pixels[0], source.revision()))
}

fn new_document(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": mode, "background": "transparent"})).unwrap();
    app
}

#[test]
fn a_plate_preview_follows_edits_and_ends_with_proof_colors() {
    let mut app = new_document("cmyk");
    app.run("edit.fill", json!({"contents": "color", "color": "#808080", "colorCmyk": [0.0, 0.0, 0.0, 0.5]})).unwrap();
    assert!(plate(&mut app).is_none(), "without Proof Colors");

    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    let (cyan, turned_on) = plate(&mut app).unwrap();
    assert_eq!(cyan, Color32::WHITE, "black ink alone is not on the cyan plate");

    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    let (black, other_plate) = plate(&mut app).unwrap();
    assert!(black.r().abs_diff(128) <= 1 && black.r() == black.g() && black.g() == black.b(), "{black:?}");
    assert_ne!(other_plate, turned_on);

    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    assert_eq!(plate(&mut app).unwrap().0, Color32::WHITE, "after an edit");
    app.run("select.all", json!({})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    assert_eq!(plate(&mut app).unwrap().0, Color32::TRANSPARENT, "the transparency grid shows through");
    for _ in 0..3 {
        app.run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(plate(&mut app).unwrap().0, black, "after Undo");

    app.run("view.proofColors", json!({})).unwrap();
    assert!(plate(&mut app).is_none(), "with Proof Colors off");
}

#[test]
fn quick_mask_tints_the_plate_and_one_channel_shows_without_it() {
    let mut app = new_document("cmyk");
    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let (tinted, _) = plate(&mut app).unwrap();
    assert!(tinted.r() > 250 && tinted.g() < 200 && tinted.a() == 255, "{tinted:?}");
    app.run("select.editInQuickMaskMode", json!({})).unwrap();

    app.run("channel.target", json!({"channel": "cyan"})).unwrap();
    assert!(plate(&mut app).is_none(), "the cyan channel alone");
}

/// A visible spot channel prints over the composite, not over the plate of another ink; an alpha channel still tints it.
#[test]
fn a_spot_ink_stays_off_the_plate() {
    let mut app = new_document("cmyk");
    app.run("edit.fill", json!({"contents": "color", "color": "#000000", "colorCmyk": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    assert_eq!(plate(&mut app).unwrap().0, Color32::WHITE);

    app.run("select.all", json!({})).unwrap();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#ff0000", "solidity": 0})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Ink", "visible": true})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.channel_view.alpha_shown(0) && st.doc.channels[0].spot.is_some() && st.doc.channels[0].surface.pixel(0, 0)[0] > 0.9);
    assert_eq!(plate(&mut app).unwrap().0, Color32::WHITE, "with a solid spot ink");

    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Ink", "visible": true})).unwrap();
    app.run("channel.setVisible", json!({"channel": "Alpha 1", "visible": true})).unwrap();
    let (tinted, _) = plate(&mut app).unwrap();
    assert!(tinted.r() > 250 && tinted.g() < 200 && tinted.a() == 255, "{tinted:?}");
}

#[test]
fn an_rgb_document_keeps_the_composite() {
    let mut app = new_document("rgb");
    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    let id = app.session.documents()[0].doc.id;
    assert!(app.session.color().proof_ref(id).unwrap().enabled);
    assert!(plate(&mut app).is_none());
}

/// Another active layer changes no pixel of the document, so the plate has to be told from the last one by the view itself.
#[test]
fn show_active_layer_only_draws_the_plate_of_that_layer() {
    let mut app = new_document("cmyk");
    app.run("edit.fill", json!({"contents": "color", "color": "#000000", "colorCmyk": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    let below = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    let (white, all_layers) = plate(&mut app).unwrap();
    assert_eq!(white, Color32::WHITE);

    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    let (_, upper) = plate(&mut app).unwrap();
    assert_ne!(upper, all_layers);
    app.run("layer.select", json!({"layer": below.0})).unwrap();
    let (black, lower) = plate(&mut app).unwrap();
    assert_eq!(black, Color32::BLACK);
    assert_ne!(lower, upper);
}

/// Semi-transparent pixels mix with the transparency grid in linear light, as the composite's do; a Background covers it.
#[test]
fn the_transparency_grid_mixes_with_the_plate_in_linear_light() {
    let view = craft::behavior::CanvasView::new(egui::Rect::ZERO, Default::default(), 1.0);
    let checker = BakedChecker::of(&view, 1.0, 8.0, [[255; 3], [204; 3]]);
    assert!(checker.is_some());
    let mut app = new_document("cmyk");
    app.run("edit.fill", json!({"contents": "color", "color": "#000000", "colorCmyk": [0.0, 0.0, 0.0, 1.0], "opacity": 50})).unwrap();
    app.run("view.proofSetup.workingBlackPlate", json!({})).unwrap();
    let ctx = app.ctx().clone();
    let first = |app: &mut PhotocraftApp| {
        let source = OverlayPrep::over_checker(app, &ctx, 0, None, None, checker).unwrap().source(app);
        let mut out = ColorImage::filled([1, 1], Color32::TRANSPARENT);
        source.read(PixelRect::new(0, 0, 1, 1), 1, &mut out);
        (out.pixels[0], source.revision())
    };
    let (mixed, over_cells) = first(&mut app);
    // Half black over white: 0.5 of its light, not of its value (128).
    assert!(mixed.a() == 255 && mixed.r().abs_diff(188) <= 1, "{mixed:?}");
    assert_ne!(plate(&mut app).unwrap().1, over_cells, "without the cells mixed in");

    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(first(&mut app).1, plate(&mut app).unwrap().1, "other cells draw nothing again under a Background");
}

/// Exposure and gamma show in the plate, which the composite's separation applies them to, on both sides of a comparison.
#[test]
fn the_32_bit_preview_shows_in_the_plate_and_in_the_opened_image_beside_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "cmyk", "depth": 32})).unwrap();
    app.run("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    let opened_shows_inks = |app: &PhotocraftApp| {
        let opened = app.session.before_image().unwrap();
        super::channel_view::Overlay::of(app, 0, &opened, None).is_some_and(|overlay| overlay.replaces_composite())
    };
    assert!(plate(&mut app).is_some() && opened_shows_inks(&app));
    for options in [json!({"exposure": 1, "gamma": 1}), json!({"exposure": 0, "gamma": 2})] {
        app.run("view.thirtyTwoBitPreviewOptions", options.clone()).unwrap();
        assert!(plate(&mut app).is_none() && !opened_shows_inks(&app), "{options}");
    }
    // The opened image is a 32-bit one still, and shown as the current one is.
    app.run("image.mode.bits16", json!({})).unwrap();
    assert!(plate(&mut app).is_some() && opened_shows_inks(&app), "at 16 bits");
}
