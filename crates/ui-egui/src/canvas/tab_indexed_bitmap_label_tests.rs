//! #17607: an Indexed document's tab reads "(Index)" and a Bitmap document's "(Bitmap)", with no
//! bit depth; the other colour modes keep "(RGB/8)" and so on.

use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

/// The document tab's title; the tab's modified mark is not part of the text.
fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn only_indexed_and_bitmap_documents_name_their_mode_without_a_bit_depth() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "name": "oracle"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (RGB/8)");
    for (command, params, label) in [
        ("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false}), "Index"),
        ("image.mode.rgb", json!({}), "RGB/8"),
        ("image.mode.cmyk", json!({}), "CMYK/8"),
        ("image.mode.lab", json!({}), "Lab/8"),
        ("image.mode.grayscale", json!({}), "Gray/8"),
        ("image.mode.bitmap", json!({"method": "threshold"}), "Bitmap"),
    ] {
        app.run(command, params).unwrap();
        assert_eq!(title(&app), format!("oracle @ 100% ({label})"), "{command}");
    }
}
