//! #28472: with a spot channel, one ink or every ink targeted the toolbar chips draw greys, and the Default Colors
//! icon is white over black for one of them, black over white for every ink. The stored colours do not change.

use photocraft_engine::ToolState;
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::json;

use super::{chip_colors, default_icon_colors};
use crate::PhotocraftApp;
use crate::panels::region_versions::toolbar_footer;

const STORED: [[f32; 4]; 2] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];

fn app_in(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    app
}

fn set_colors(app: &mut PhotocraftApp, colors: [[f32; 4]; 2]) {
    [app.session.tools.foreground, app.session.tools.background] = colors;
}

/// The current target draws the stored colours as greys, black and white as they are, and shows `icon`.
/// Returns the greys.
fn check(app: &mut PhotocraftApp, icon: [[f32; 4]; 2], what: &str) -> [[f32; 4]; 2] {
    set_colors(app, ToolState::PIXEL_COLORS);
    for (drawn, stored) in chip_colors(app).into_iter().zip(ToolState::PIXEL_COLORS) {
        assert!(drawn.iter().zip(stored).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: black and white, got {drawn:?}");
    }
    set_colors(app, STORED);
    let greys = chip_colors(app);
    for [r, g, b, _] in greys {
        assert!((r - g).abs() < 1e-3 && (g - b).abs() < 1e-3 && r > 0.05 && r < 0.95, "{what}: a mid grey, got {:?}", [r, g, b]);
    }
    assert_eq!([app.session.tools.foreground, app.session.tools.background], STORED, "{what}: stored");
    assert_eq!(default_icon_colors(app), icon, "{what}: icon");
    greys
}

#[test]
fn a_spot_channel_and_inks_draw_grey_chips_and_their_default_icon() {
    let mut app = app_in("rgb");
    app.run("channel.newSpot", json!({"name": "Ink"})).unwrap();
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    let spot = check(&mut app, ToolState::MASK_COLORS, "a spot channel");
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    set_colors(&mut app, STORED);
    assert_eq!(chip_colors(&app), spot, "an RGB document's spot channel takes the levels of its colour channels");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    set_colors(&mut app, STORED);
    assert_eq!((chip_colors(&app), default_icon_colors(&app)), (STORED, ToolState::PIXEL_COLORS), "back on the composite");

    // Black and white chips look the same on both targets, so the icon alone has to run the footer again.
    set_colors(&mut app, ToolState::PIXEL_COLORS);
    let composite = toolbar_footer(&app);
    app.session.active_mut().unwrap().channel_view.target = ChannelTarget::Alpha(0);
    assert_ne!(toolbar_footer(&app), composite, "the footer follows the icon");

    let mut app = app_in("rgb");
    app.run("image.mode.multichannel", json!({})).unwrap();
    check(&mut app, ToolState::PIXEL_COLORS, "every ink");
    app.run("channel.target", json!({"channel": {"alpha": 1}})).unwrap();
    check(&mut app, ToolState::MASK_COLORS, "one ink");

    let mut app = app_in("gray");
    app.run("image.mode.multichannel", json!({})).unwrap();
    assert!(app.session.active().unwrap().channel_view.all_inks, "a lone ink is targeted as every ink");
    check(&mut app, ToolState::MASK_COLORS, "a document's only ink");
}
