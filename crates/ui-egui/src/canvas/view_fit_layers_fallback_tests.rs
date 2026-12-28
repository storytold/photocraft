use super::{DRect, PhotocraftApp, Rect64, ViewCommands, layer_fit_bounds};
use crate::canvas::testing;
use serde_json::json;

#[test]
fn fitting_an_empty_layer_uses_the_same_zoom_and_centre_as_fit_on_screen() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 1200, "height": 800})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    testing::frame(&mut app);
    let mut fit = |command| {
        app.ui.views[0].request(ViewCommands::TwoHundredPercent);
        testing::frame(&mut app);
        app.ui.views[0].request(command);
        testing::frame(&mut app);
        (app.ui.views[0].zoom, app.ui.views[0].center)
    };
    let document = fit(ViewCommands::FitOnScreen);
    assert!(document.0 < 2.0);
    assert_eq!(fit(ViewCommands::FitLayers), document);
}

#[test]
fn empty_or_partly_overhanging_layers_request_document_fit() {
    let canvas = DRect::new(0, 0, 1200, 800);
    let edge = DRect::new(1150, 300, 1250, 380);
    for bounds in [DRect::EMPTY, edge] {
        assert_eq!(layer_fit_bounds(bounds, canvas, true), Rect64::ZERO);
    }
    assert_eq!(layer_fit_bounds(edge, canvas, false), Rect64::new(1150., 300., 1250., 380.));
    for bounds in [DRect::new(100, 100, 200, 180), DRect::new(1250, 300, 1350, 380), DRect::new(-10, -10, 1210, 810)] {
        assert_ne!(layer_fit_bounds(bounds, canvas, true), Rect64::ZERO);
    }
}
