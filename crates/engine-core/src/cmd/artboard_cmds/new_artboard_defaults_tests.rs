use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

#[test]
fn new_artboard_defaults_use_canvas_and_ignore_custom_names() {
    let doc = Document::new("test", Size::new(640, 480), ColorMode::Rgb, SampleType::U8);
    assert_eq!(super::new_artboard_dialog_defaults(&doc), ("Artboard 1".into(), 640, 480));

    let mut session = super::Session::new();
    session.execute("file.new", json!({"width": 640, "height": 480})).unwrap();
    session.execute("layer.new.artboard", json!({"name": "Scripted", "rect": [0, 0, 300, 200]})).unwrap();
    assert_eq!(super::new_artboard_dialog_defaults(&session.active().unwrap().doc), ("Artboard 1".into(), 300, 200));
}

#[test]
fn new_artboard_defaults_use_highest_numbered_name_and_topmost_board_size() {
    let mut session = super::Session::new();
    session.execute("file.new", json!({"width": 640, "height": 480})).unwrap();
    let lower = session.execute("layer.new.artboard", json!({"name": "Artboard 5", "rect": [0, 0, 100, 120]})).unwrap();
    session.execute("layer.new.artboard", json!({"name": "Artboard 1", "rect": [300, 0, 50, 40]})).unwrap();
    session.execute("layer.select", json!({"layer": lower["layer"]})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert_eq!(super::new_artboard_dialog_defaults(doc), ("Artboard 6".into(), 50, 40));
}

#[test]
fn large_artboard_numbers_increment_without_an_integer_limit() {
    let mut session = super::Session::new();
    session.execute("file.new", json!({"width": 640, "height": 480})).unwrap();
    session.execute("layer.new.artboard", json!({"name": "Artboard 99999999999999999999", "rect": [0, 0, 100, 120]})).unwrap();
    let doc = &session.active().unwrap().doc;
    assert_eq!(super::new_artboard_dialog_defaults(doc), ("Artboard 100000000000000000000".into(), 100, 120));
}
