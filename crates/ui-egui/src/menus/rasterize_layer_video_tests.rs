//! #30592: Layer › Rasterize › Layer is enabled on a video layer, as Rasterize › Video is.

use serde_json::json;

use super::*;

fn enabled(app: &mut PhotocraftApp, id: &str) -> bool {
    menu_rows(app).into_iter().find(|r| r.command.id == id).unwrap().enabled
}

#[test]
fn layer_is_enabled_on_a_video_layer_and_still_greyed_on_a_pixel_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(!enabled(&mut app, "layer.rasterize.layer"), "a pixel layer has nothing to rasterize");
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    assert!(enabled(&mut app, "layer.rasterize.video"));
    assert!(enabled(&mut app, "layer.rasterize.layer"));
    app.run("layer.rasterize.layer", json!({})).unwrap();
    assert!(!enabled(&mut app, "layer.rasterize.video"), "it is a pixel layer now");
    assert!(!enabled(&mut app, "layer.rasterize.layer"));
}
