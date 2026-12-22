//! #26515: Save for Web's Eyedropper tool. The dialog reports the pane and the point of its picture a click landed on;
//! the app answers the colour of that pixel as the pane shows it: the document for Original, the encode for the
//! optimised panes.

use craft::ui::patterns::form_dialogs::{WebFormat, WebPane};

use super::tests::{app, pass, set_option};
use super::*;

/// The document "web" (120 x 80), red on its left half and blue on its right, with Save for Web open on it as PNG-24
/// and its panes encoded. Returns the app and the document's id.
fn split_document() -> (Box<PhotocraftApp>, u64) {
    let mut app = app();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 0, "width": 60, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let id = open_web(&mut app).expect("an open document");
    set_option(&mut app, id, "format", json!(WebFormat::Png24));
    pass(&mut app);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    let doc = app.session.active().expect("a document").doc.id.0;
    (app, doc)
}

/// Whether `rgb` is mostly red (`true`) or mostly blue (`false`).
fn reddish(rgb: [u8; 3]) -> bool {
    rgb[0] > rgb[2]
}

#[test]
fn the_eyedropper_reads_the_original_pixel_under_the_click() {
    let (app, doc) = split_document();
    let left = web::sampled(app.ctx(), doc, WebPane::Original, egui::pos2(10.0, 40.0)).expect("Original has a picture");
    let right = web::sampled(app.ctx(), doc, WebPane::Original, egui::pos2(110.0, 40.0)).expect("Original has a picture");
    assert!(reddish(left) && !reddish(right), "left {left:?}, right {right:?}");
}

#[test]
fn the_eyedropper_reads_the_encoded_pixel_under_the_click() {
    let (app, doc) = split_document();
    let left = web::sampled(app.ctx(), doc, WebPane::Encoded(0), egui::pos2(10.0, 40.0)).expect("the optimised pane has a picture");
    let right = web::sampled(app.ctx(), doc, WebPane::Encoded(0), egui::pos2(110.0, 40.0)).expect("the optimised pane has a picture");
    assert!(reddish(left) && !reddish(right), "left {left:?}, right {right:?}");
    // A point past the picture's edge reads the nearest pixel instead of nothing.
    let outside = web::sampled(app.ctx(), doc, WebPane::Encoded(0), egui::pos2(500.0, 40.0)).expect("a point past the edge reads the edge");
    assert!(!reddish(outside), "{outside:?}");
}

#[test]
fn a_pane_without_a_picture_answers_nothing() {
    let (app, doc) = split_document();
    assert!(web::sampled(app.ctx(), doc, WebPane::Encoded(2), egui::pos2(10.0, 40.0)).is_none(), "2-Up encodes no third pane");
}
