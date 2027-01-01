//! A size preset keeps the board's orientation and top-left corner (#31350).

use serde_json::json;

#[test]
fn a_preset_follows_the_existing_board() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 1600, "height": 1600})).unwrap();
    for (w, h, width, height) in [(400, 300, 1334, 750), (400, 600, 750, 1334), (400, 400, 750, 1334)] {
        let board = session.execute("layer.new.artboard", json!({"rect": [40, 60, w, h]})).unwrap();
        let result = session.execute("layer.artboard.set", json!({"layer": board["layer"], "preset": "iPhone 8/7/6"})).unwrap();
        assert_eq!(result["rect"], json!([40, 60, width, height]));
    }
}
