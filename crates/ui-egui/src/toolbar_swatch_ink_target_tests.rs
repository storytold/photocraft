//! #28472: with a spot channel, one ink or every ink targeted the toolbar chips draw greys, and the Default Colors
//! icon is white over black for one of them, black over white for every ink. The stored colours do not change.

use photocraft_engine::ToolState;
use serde_json::{Value, json};

use super::{chip_colors, default_icon_colors};
use crate::PhotocraftApp;
use crate::panels::region_versions::toolbar_footer;

const STORED: [[f32; 4]; 2] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];

fn app_with(commands: &[(&str, Value)]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
    for (id, params) in commands {
        app.run(id, params.clone()).unwrap();
    }
    app
}

/// The current target draws both chips as greys, keeps the stored colours and black and white, and shows `icon`.
fn check(app: &mut PhotocraftApp, icon: [[f32; 4]; 2], what: &str) {
    [app.session.tools.foreground, app.session.tools.background] = STORED;
    for [r, g, b, _] in chip_colors(app) {
        assert!((r - g).abs() < 1e-3 && (g - b).abs() < 1e-3 && r > 0.05 && r < 0.95, "{what}: a mid grey, got {:?}", [r, g, b]);
    }
    assert_eq!([app.session.tools.foreground, app.session.tools.background], STORED, "{what}: stored");
    [app.session.tools.foreground, app.session.tools.background] = ToolState::PIXEL_COLORS;
    for (drawn, stored) in chip_colors(app).into_iter().zip(ToolState::PIXEL_COLORS) {
        assert!(drawn.iter().zip(stored).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: black and white, got {drawn:?}");
    }
    assert_eq!(default_icon_colors(app), icon, "{what}: icon");
}

#[test]
fn a_spot_channel_and_inks_draw_grey_chips_and_their_default_icon() {
    let mut app = app_with(&[("channel.newSpot", json!({"name": "Ink"})), ("channel.target", json!({"channel": "composite"}))]);
    [app.session.tools.foreground, app.session.tools.background] = ToolState::PIXEL_COLORS;
    let composite = toolbar_footer(&app);
    app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    [app.session.tools.foreground, app.session.tools.background] = ToolState::PIXEL_COLORS;
    assert_ne!(toolbar_footer(&app), composite, "the footer runs again for the icon alone");
    check(&mut app, ToolState::MASK_COLORS, "a spot channel");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    [app.session.tools.foreground, app.session.tools.background] = STORED;
    assert_eq!((chip_colors(&app), default_icon_colors(&app)), (STORED, ToolState::PIXEL_COLORS), "back on the composite");

    let mut app = app_with(&[("image.mode.multichannel", json!({}))]);
    check(&mut app, ToolState::PIXEL_COLORS, "every ink");
    app.run("channel.target", json!({"channel": {"alpha": 1}})).unwrap();
    check(&mut app, ToolState::MASK_COLORS, "one ink");
}
