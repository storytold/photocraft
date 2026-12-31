//! #26515: Save for Web's Eyedropper tool. The dialog reports the pane and the point of its picture a click landed on;
//! the app answers the colour of that pixel as the pane shows it: the document for Original, the encode for the
//! optimised panes.

use craft::ui::patterns::form_dialogs::{WebFormat, WebPane};

use super::tests::{app, pass, set_option};
use super::*;

/// The document "web" (120 x 80), red through column 62 and blue from column 63, with Save for Web open on it as PNG-24
/// and its panes encoded. Returns the app and the document's id.
fn split_document() -> (Box<PhotocraftApp>, u64) {
    let mut app = app();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 63, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 63, "y": 0, "width": 57, "height": 80})).unwrap();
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
fn integer_coordinates_select_the_pixel_on_the_color_boundary() {
    let (app, doc) = split_document();
    for pane in [WebPane::Original, WebPane::Encoded(0)] {
        let sample = |x| web::sampled(app.ctx(), doc, pane, egui::pos2(x, 40.0)).unwrap();
        let (left, right) = (sample(62.0), sample(63.0));
        assert!(left[0] > left[2] && right[2] > right[0], "{left:?}, {right:?}");
    }
}

#[test]
fn a_pane_without_a_picture_answers_nothing() {
    let (app, doc) = split_document();
    assert!(web::sampled(app.ctx(), doc, WebPane::Encoded(2), egui::pos2(10.0, 40.0)).is_none(), "2-Up encodes no third pane");
}

#[test]
fn closing_or_replacing_the_dialog_releases_its_sample_pixels() {
    for replace in [false, true] {
        let (mut app, doc) = split_document();
        let ctx = app.ctx().clone();
        let id = open_web(&mut app).unwrap();
        let sample = |pane| web::sampled(&ctx, doc, pane, egui::pos2(1.0, 1.0));
        assert!(sample(WebPane::Original).is_some() && sample(WebPane::Encoded(0)).is_some());
        if replace {
            app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
            open_web(&mut app).unwrap();
            let next = app.session.active().unwrap().doc.id.0;
            assert!(web::sampled(&ctx, next, WebPane::Original, egui::pos2(1.0, 1.0)).is_some());
        } else {
            assert!(app.framework.dialogs.cancel_by_id(&ctx, id));
            take(&mut app, &ctx);
        }
        assert!(sample(WebPane::Original).is_none() && sample(WebPane::Encoded(0)).is_none());
    }
}
