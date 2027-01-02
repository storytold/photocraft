use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

/// An Indexed document whose one layer is not a Background, named `name`. New Layer is not
/// available in Indexed Color (#17370): a transparent document converted with Transparency on
/// keeps one layer, the Index layer, which has the Background traits (#29076). An opacity below 1
/// makes it an ordinary layer, and it is then renamed.
fn indexed_with_layer(name: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle", "depth": 8, "background": "transparent"})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "adaptive", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    // An opacity below 1 makes the Index layer an ordinary one.
    app.run("layer.setProps", json!({"layer": layer.0, "opacity": 0.5})).unwrap();
    app.run("layer.renameLayer", json!({"layer": layer.0, "name": name})).unwrap();
    app
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
}

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn an_indexed_document_shows_a_depth_for_its_layer_mask_but_not_for_quick_mask() {
    let mut app = indexed_with_layer("Top");
    assert_eq!(title(&app), "oracle @ 100% (Top, Index)");
    quick_mask(&mut app, true);
    assert_eq!(title(&app), "oracle @ 100% (Top, Quick Mask)");
    quick_mask(&mut app, false);
    assert_eq!(title(&app), "oracle @ 100% (Top, Index)");

    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.layerMask.revealAll", json!({"layer": layer.0})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, Layer Mask/8)");
}
