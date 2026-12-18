use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

#[test]
fn new_artboard_defaults_use_canvas_and_ignore_custom_names() {
    let doc = Document::new("test", Size::new(640, 480), ColorMode::Rgb, SampleType::U8);
    assert_eq!(super::new_artboard_dialog_defaults(&doc), ("Artboard 1".into(), 640, 480));
}

#[test]
fn new_artboard_defaults_use_highest_numbered_name_and_topmost_board_size() {
    let mut session = super::Session::new();
    session.execute("file.new", json!({"width": 640, "height": 480})).unwrap();
    session.execute("layer.new.artboard", json!({"name": "Artboard 4294967295", "rect": [0, 0, 100, 120]})).unwrap();
    session.execute("layer.new.artboard", json!({"name": "Custom", "rect": [300, 0, 220, 180]})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert_eq!(super::new_artboard_dialog_defaults(doc), ("Artboard 4294967296".into(), 220, 180));
}
