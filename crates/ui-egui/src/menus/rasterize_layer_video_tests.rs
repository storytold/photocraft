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

/// With a video layer and a pixel layer selected, Layer stays greyed whichever is active, as on main: the command leaves
/// the video layer alone among several layers.
#[test]
fn layer_stays_greyed_for_a_video_and_a_pixel_layer_selected_together() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let video = app.session.active().unwrap().active_layer.unwrap();
    for (first, active) in [(pixel, video), (video, pixel)] {
        app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        assert!(!enabled(&mut app, "layer.rasterize.layer"));
    }
}

/// A vector mask on the video layer is work the command did before this change: it keeps the entry enabled in a
/// selection of several layers.
#[test]
fn layer_stays_enabled_for_a_video_layer_with_a_vector_mask_and_a_pixel_layer_selected_together() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixel = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let video = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    for (first, active) in [(pixel, video), (video, pixel)] {
        app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        assert!(enabled(&mut app, "layer.rasterize.layer"));
    }
}

/// Before the clip starts Rasterize › Video is greyed, and so is Layer: the command leaves the layer alone there.
#[test]
fn layer_is_greyed_on_a_video_layer_before_its_clip_starts() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("move clip", |doc, _| {
            doc.layer_mut(id).unwrap().video.as_mut().unwrap().start = 3;
            photocraft_engine::video_cmds::sync(doc);
            Ok(())
        })
        .unwrap();
    assert!(!enabled(&mut app, "layer.rasterize.video"));
    assert!(!enabled(&mut app, "layer.rasterize.layer"));
}
