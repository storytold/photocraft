//! #27767: in an 8-bit Grayscale document the toolbar's foreground and background chips draw each colour as a grey,
//! the same one a Bitmap document draws; the stored colours keep their RGB values.

use serde_json::json;

use super::chip_colors;
use crate::PhotocraftApp;

const FG: [f32; 4] = [200.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0, 1.0];
const BG: [f32; 4] = [20.0 / 255.0, 120.0 / 255.0, 200.0 / 255.0, 1.0];

fn app_in(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    app.session.tools.foreground = FG;
    app.session.tools.background = BG;
    app
}

#[test]
fn grayscale_8_bit_chips_draw_greys_and_keep_the_stored_colours() {
    let app = app_in("gray", 8);
    let chips = chip_colors(&app);
    assert_eq!(chips, chip_colors(&app_in("bitmap", 1)));
    for c in chips {
        let [r, g, b, _] = egui::Color32::from(crate::panels::color::srgba(c)).to_array();
        assert!(r == g && g == b, "not a grey: {r} {g} {b}");
    }
    assert_eq!([app.session.tools.foreground, app.session.tools.background], [FG, BG]);
}

#[test]
fn grayscale_16_and_32_bit_chips_draw_the_stored_colours() {
    for depth in [16, 32] {
        assert_eq!(chip_colors(&app_in("gray", depth)), [FG, BG], "{depth}");
    }
}
