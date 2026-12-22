//! #17605: in a Bitmap document the toolbar's foreground and background chips draw each colour as its grey
//! equivalent in the Gray working space; the stored colours keep their RGB values. Other modes draw them as stored.

use serde_json::json;

use super::chip_colors;
use crate::PhotocraftApp;

fn app_in(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    app
}

fn levels(c: [f32; 4]) -> [f32; 3] {
    [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0]
}

/// The 8-bit colour a chip draws.
fn drawn(c: [f32; 4]) -> [u8; 4] {
    egui::Color32::from(crate::panels::color::srgba(c)).to_array()
}

fn stored(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

/// Foreground, background and the greys their chips draw, measured in the reference application (#18311).
#[test]
fn bitmap_chips_draw_the_measured_grey_and_keep_the_stored_colours() {
    let dot_gain = [
        ([255, 0, 0], [0, 0, 255], [129, 70]),
        ([0, 255, 0], [255, 255, 0], [221, 248]),
        ([128, 128, 128], [64, 64, 64], [128, 64]),
        ([220, 30, 30], [200, 200, 200], [115, 200]),
        ([0, 255, 255], [255, 0, 255], [229, 145]),
        ([160, 40, 90], [30, 90, 60], [89, 79]),
    ];
    let gamma22 = [([255, 0, 0], [0, 0, 255], [130, 69])];
    let mut app = app_in("bitmap");
    for (working, cases) in [("dot-gain-20-compat", &dot_gain[..]), ("gray-gamma-2.2", &gamma22[..])] {
        app.run("edit.colorSettings", json!({"workingGray": working})).unwrap();
        for &(fg, bg, greys) in cases {
            app.session.tools.foreground = stored(fg);
            app.session.tools.background = stored(bg);
            assert_eq!(chip_colors(&app).map(drawn), greys.map(|g| [g, g, g, 255]), "{working}: {fg:?} {bg:?}");
            assert_eq!([app.session.tools.foreground, app.session.tools.background], [stored(fg), stored(bg)], "the stored colours keep their RGB");
        }
    }
}

/// An alias of the default working grey, and an id that does not resolve and falls back to it, draw as the default.
#[test]
fn bitmap_chips_draw_the_default_grey_for_an_alias_and_an_unresolved_working_grey() {
    use photocraft_engine::color_cmds::ColorExt;
    for working in ["dotgain20", "no-such-profile"] {
        let mut app = app_in("bitmap");
        app.session.color_mut().settings.working_gray = working.into();
        assert_eq!(chip_colors(&app).map(drawn), [[129, 129, 129, 255], [70, 70, 70, 255]], "{working}");
    }
}

#[test]
fn other_modes_draw_the_stored_colours() {
    for mode in ["rgb", "gray", "cmyk", "lab"] {
        let app = app_in(mode);
        assert_eq!(chip_colors(&app), [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]], "{mode}");
    }
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    assert_eq!(chip_colors(&app)[0], [1.0, 0.0, 0.0, 1.0], "no document");
}

#[test]
fn bitmap_chips_read_the_stored_colours_as_srgb_whatever_the_rgb_working_space() {
    use photocraft_engine::color_cmds::ColorExt;
    let srgb = chip_colors(&app_in("bitmap"));
    let mut app = app_in("bitmap");
    app.session.color_mut().settings.working_rgb = "display-p3".into();
    let p3 = chip_colors(&app);
    // The tool colours are sRGB: a Display P3 working RGB must not change the grey they draw as.
    for (a, b) in srgb.iter().zip(&p3) {
        let (a, b) = (levels(*a), levels(*b));
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.5), "sRGB working {a:?}, Display P3 working {b:?}");
    }
}

#[path = "swatches_mask_target_tests.rs"]
mod swatches_mask_target_tests;
