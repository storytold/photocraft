//! #28513: the toolbar draws its swatches as greys while a smart filter mask is targeted, as it
//! does for a layer mask, and keeps the stored colours.

use serde_json::json;

use super::chip_colors;
use crate::PhotocraftApp;

/// A smart object with a blur, whose filter mask is the target.
fn app(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white", "depth": depth})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    app.sync_views();
    app
}

fn target(app: &mut PhotocraftApp, filter_mask: bool) {
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    app.ui.filter_mask_target = filter_mask.then_some(id);
    app.sync_views();
    assert_eq!(app.filter_mask_targeted(), filter_mask);
}

/// As drawn, in 8 bits: the colour conversion leaves tiny differences between the components.
fn grey(colour: [f32; 4]) -> bool {
    let [r, g, b, _] = colour.map(|v| (v * 255.0).round() as u8);
    r == g && g == b
}

fn bytes(colours: [[f32; 4]; 2]) -> [[u8; 4]; 2] {
    colours.map(|c| c.map(|v| (v * 255.0).round() as u8))
}

#[test]
fn a_targeted_filter_mask_draws_the_swatches_as_greys() {
    // The layer mask draws another grey at 16 bit than at 8 bit (#27758).
    for depth in [8, 16] {
        let mut app = app(depth);
        target(&mut app, true);
        app.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#00c800"})).unwrap();
        let drawn = chip_colors(&app);
        assert!(drawn.into_iter().all(grey), "{depth} bit: {drawn:?}");
        let stored = bytes([app.session.tools.foreground, app.session.tools.background]);
        assert_eq!(stored, [[0xdc, 0x1e, 0x1e, 0xff], [0, 0xc8, 0, 0xff]], "the stored colours stay");

        // As with a layer mask targeted.
        let mut layer = self::app(depth);
        layer.run("layer.layerMask.revealAll", json!({})).unwrap();
        layer.ui.mask_target = true;
        layer.sync_views();
        layer.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#00c800"})).unwrap();
        assert!(layer.layer_mask_targeted());
        assert_eq!(chip_colors(&layer), drawn, "{depth} bit");
    }
}

#[test]
fn the_smart_object_itself_shows_its_colours() {
    let mut app = app(8);
    app.run("tools.setColors", json!({"foreground": "#0000ff", "background": "#ffff00"})).unwrap();
    let colours = chip_colors(&app);
    assert!(!colours.into_iter().any(grey), "{colours:?}");
    target(&mut app, true);
    app.run("tools.setColors", json!({"foreground": "#dc1e1e", "background": "#00c800"})).unwrap();
    assert!(chip_colors(&app).into_iter().all(grey));
    target(&mut app, false);
    assert_eq!(chip_colors(&app), colours, "after a visit to the filter mask");
}
