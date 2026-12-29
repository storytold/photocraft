//! #17925 (EPIC-ZOOM-TOOL #12065): the least zoom is 200 / the shorter side in percent, never above 50 % and never below
//! 0.1 %, for `ui.set` and View › Zoom Out alike.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{control, ctx, shown};

fn app(width: u32, height: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    app.sync_views();
    shown(&mut app);
    app
}

fn zoom(app: &PhotocraftApp) -> f64 {
    f64::from(app.ui.views[app.session.active_index().unwrap()].zoom)
}

#[test]
fn a_zoom_set_below_the_least_one_lands_on_two_pixels_of_the_shorter_side() {
    // Measured in the reference application.
    let mut app = app(1473, 817);
    control(&mut app, "ui.set", json!({"zoom": 0.000_01}));
    let got = zoom(&app) * 100.0;
    assert!((got / 0.2448 - 1.0).abs() < 1e-3, "least zoom {got} %, expected 0.2448 %");
}

#[test]
fn zoom_out_on_a_one_pixel_document_steps_to_the_cap_and_stops() {
    let mut app = app(1, 1);
    control(&mut app, "ui.set", json!({"zoom": 1.0}));
    let context = ctx(&app);
    let mut steps = Vec::new();
    for _ in 0..3 {
        crate::menus::invoke(&mut app, &context, "view.zoomOut", json!({})).unwrap();
        shown(&mut app);
        steps.push(zoom(&app) * 100.0);
    }
    let expected = [200.0 / 3.0, 50.0, 50.0];
    assert!(steps.iter().zip(expected).all(|(got, want)| (got / want - 1.0).abs() < 1e-3), "Zoom Out from 100 %: {steps:?}");
}
