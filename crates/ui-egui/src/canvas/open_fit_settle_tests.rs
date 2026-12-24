//! #24491, #24493: a new document is fitted on the first pass that draws its canvas, and the window can still change
//! size or scale after that pass at startup. The document then fits the canvas the window settles to, unless the
//! user changed the view first.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ctx, shown, view, window};

/// A 3000 x 2000 document opened and shown in a window of `size` points.
fn opened_in(size: egui::Vec2) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    window(&mut app, size);
    app.run("file.new", json!({"width": 3000, "height": 2000})).unwrap();
    app.sync_views();
    shown(&mut app);
    app
}

/// The active view's zoom in device pixels per document pixel.
fn device_zoom(app: &PhotocraftApp) -> f64 {
    view(app).unwrap().zoom * f64::from(ctx(app).pixels_per_point())
}

#[test]
fn a_new_document_fits_the_window_it_settles_to() {
    let mut app = opened_in(egui::vec2(700.0, 450.0));
    let first = device_zoom(&app);
    window(&mut app, egui::vec2(1400.0, 900.0));
    shown(&mut app);
    assert!(device_zoom(&app) > first, "the grown window shows the document larger: {} after {first}", device_zoom(&app));
}

#[test]
fn a_new_document_fits_again_when_the_interface_scale_settles() {
    let mut app = opened_in(egui::vec2(1400.0, 900.0));
    let first = device_zoom(&app);
    app.run("prefs.set", json!({"path": "interface.uiScale", "value": "150"})).unwrap();
    shown(&mut app);
    shown(&mut app);
    assert!(ctx(&app).pixels_per_point() > 1.0, "the scale applied");
    assert!(device_zoom(&app) > first, "the document fits the larger canvas in device pixels: {} after {first}", device_zoom(&app));
}

#[test]
fn a_view_the_user_zoomed_keeps_its_zoom_when_the_window_grows() {
    let mut app = opened_in(egui::vec2(700.0, 450.0));
    let context = ctx(&app);
    crate::menus::invoke(&mut app, &context, "view.zoomOut", json!({})).unwrap();
    shown(&mut app);
    let zoomed = device_zoom(&app);
    window(&mut app, egui::vec2(1400.0, 900.0));
    shown(&mut app);
    assert_eq!(device_zoom(&app), zoomed, "the user's zoom stands");
}
