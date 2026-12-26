//! #28507: in a Duotone document the toolbar's foreground and background chips draw each colour as its grey prints in
//! the document's inks; the stored colours keep their RGB values.

use serde_json::{Value, json};

use super::chip_colors;
use crate::PhotocraftApp;

/// A Gray Gamma 2.2 Duotone document printed in `inks`, filled with the grey `level`.
fn duotone(level: u8, inks: &Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 8, "profile": "gray-gamma-2.2"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": format!("#{level:02x}{level:02x}{level:02x}")})).unwrap();
    app.run("image.mode.duotone", json!({"type": if inks[1].is_null() { "monotone" } else { "duotone" }, "inks": inks})).unwrap();
    app
}

/// The colour Image › Mode › RGB Color gives the grey `level` of a document with these inks.
fn printed(level: u8, inks: &Value) -> [f64; 3] {
    let mut app = duotone(level, inks);
    app.run("image.mode.rgb", json!({})).unwrap();
    let px = app.run("document.pixel", json!({"x": 4, "y": 4})).unwrap();
    [0, 1, 2].map(|i| px[i].as_f64().unwrap() * 255.0)
}

#[test]
fn duotone_chips_draw_the_grey_in_the_documents_inks() {
    // The reference application stores 0,200,0 as level 171 in Gray Gamma 2.2 (measured).
    let green = [0.0, 200.0 / 255.0, 0.0, 1.0];
    let cases = [(green, 171), ([0.0, 0.0, 0.0, 1.0], 0), ([1.0; 4], 255)];
    let (black, orange) = (json!({"name": "Black", "color": "#000000"}), json!({"name": "Orange", "color": "#ff8000"}));
    for inks in [json!([black, orange]), json!([orange])] {
        let mut app = duotone(128, &inks);
        for (color, level) in cases {
            app.session.tools.foreground = color;
            app.session.tools.background = color;
            let want = printed(level, &inks);
            for chip in chip_colors(&app) {
                let near = (0..3).all(|i| (f64::from(chip[i]) * 255.0 - want[i]).abs() <= 2.0);
                assert!(near, "{color:?} in {inks}: drawn {chip:?}, printed {want:?}");
            }
            assert_eq!([app.session.tools.foreground, app.session.tools.background], [color; 2], "the stored colours keep their RGB");
        }
    }
}
