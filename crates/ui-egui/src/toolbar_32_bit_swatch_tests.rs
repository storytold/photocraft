//! #27759: an RGB 32-bit document holds linear light, so the toolbar chips draw the foreground and background encoded
//! to sRGB. The stored colours do not change, and 8-bit and 16-bit documents draw them as stored.

use serde_json::json;

use super::chip_colors;
use crate::PhotocraftApp;

const STORED: [[f32; 4]; 2] = [[0.5, 0.25, 0.0, 1.0], [0.2, 1.0, 0.5, 1.0]];

fn app_at(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": depth})).unwrap();
    [app.session.tools.foreground, app.session.tools.background] = STORED;
    app
}

#[test]
fn rgb_32_bit_chips_draw_the_linear_colours_encoded_to_srgb() {
    let mut app = app_at(32);
    let encoded = [[187.5, 137.0, 0.0, 255.0], [123.6, 255.0, 187.5, 255.0]];
    let drawn = chip_colors(&app).map(|c| c.map(|v| v * 255.0));
    assert!(drawn.as_flattened().iter().zip(encoded.as_flattened()).all(|(a, b): (&f32, &f32)| (a - b).abs() < 0.6), "{drawn:?}");
    assert_eq!([app.session.tools.foreground, app.session.tools.background], STORED, "the stored colours do not change");
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": 8})).unwrap();
    [app.session.tools.foreground, app.session.tools.background] = STORED;
    assert_eq!(chip_colors(&app), STORED, "an 8-bit document is active again");
}

#[test]
fn rgb_32_bit_components_above_one_keep_the_stored_value() {
    let mut app = app_at(32);
    app.session.tools.foreground = [2.0, 1.5, 0.0, 0.5];
    assert_eq!(chip_colors(&app)[0], [2.0, 1.5, 0.0, 0.5]);
}

#[test]
fn lower_depths_and_two_targeted_channels_draw_the_stored_colours() {
    for depth in [8, 16] {
        assert_eq!(chip_colors(&app_at(depth)), STORED, "{depth}");
    }
    let mut app = app_at(32);
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    app.session.active_mut().unwrap().channel_view.selected_colors = vec![1];
    assert_eq!(chip_colors(&app), STORED, "two colour channels");
}
