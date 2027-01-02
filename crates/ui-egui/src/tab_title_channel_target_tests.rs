//! #17711: the document tab names the paint target after the layer — the targeted colour channel
//! ("(Top, Red/8)"), the targeted alpha channel by its own name ("(Top, Alpha 1/8)") and the Quick
//! Mask ("(Top, Quick Mask/8)"); the layer mask and the composite keep their titles.

use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

/// The tab's title; the tab's modified mark is not part of the text.
fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn the_targeted_channel_or_mask_is_named_after_the_layer_with_the_documents_depth() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle", "depth": 16})).unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    let top = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, RGB/16)");

    // A new channel is targeted as it is made, as in Photoshop.
    app.run("channel.new", json!({})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, Alpha 1/16)");
    app.run("channel.rename", json!({"channel": 0, "name": "Spot 1"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, Spot 1/16)", "the channel's own name, not a fixed one");

    for (channel, name) in [("red", "Red"), ("green", "Green"), ("blue", "Blue")] {
        app.run("channel.target", json!({"channel": channel})).unwrap();
        assert_eq!(title(&app), format!("oracle @ 100% (Top, {name}/16)"));
    }
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, RGB/16)", "the composite keeps the mode");

    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, Quick Mask/16)");
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, RGB/16)", "leaving Quick Mask brings back the mode");

    // The mask's target, as the Layers panel's thumbnail click sets it.
    app.run("layer.layerMask.revealAll", json!({"layer": top.0})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, Layer Mask/16)");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Top, RGB/16)");
}

/// #17711 leaves the Background active unmeasured, so it keeps today's title: the mode's name
/// with no layer, whatever channel is targeted. Quick Mask is
/// named over a Background all the same.
#[test]
fn the_background_keeps_the_mode_label_outside_quick_mask() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle", "depth": 8})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "the Background's tab keeps the mode");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)", "nor does an alpha channel name it");

    app.run("file.new", json!({"width": 40, "height": 30, "name": "second", "depth": 32})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(tab_title_at(&app, 1, 100.0), "second @ 100% (Quick Mask/32)");
}
