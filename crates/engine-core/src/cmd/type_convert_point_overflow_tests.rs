//! #18341: Convert to Point Text drops text the paragraph box hides; a fitting box keeps every character.

use photocraft_doc::{LayerContent, LayerId, text::TextShape};
use serde_json::json;

use crate::Session;

fn paragraph_box(s: &mut Session, text: &str, width: f32, height: f32) -> LayerId {
    s.execute("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
    let result = s
        .execute(
            "type.create",
            json!({
                "x": 100.0,
                "y": 280.0,
                "text": text,
                "font": "Arial",
                "size": 24,
                "box": [100.0, 280.0, width, height],
            }),
        )
        .unwrap();
    LayerId(result["layer"].as_u64().unwrap())
}

fn text_of(s: &Session, id: LayerId) -> String {
    let layer = s.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Text(t) = &layer.content else { panic!("expected text") };
    t.text.clone()
}

#[test]
fn overflowing_box_drops_hidden_characters() {
    let mut s = crate::session();
    let text = "Paragraph text that wraps over several lines in a box.";
    let id = paragraph_box(&mut s, text, 300.0, 30.0);
    let before = text_of(&s, id).len();
    let out = s.execute("type.convertToPointText", json!({})).unwrap();
    let after = text_of(&s, id);
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("text") };
    assert!(matches!(t.shape, TextShape::Point));
    assert!(after.len() < before, "kept {after:?} from {text:?}");
    assert!(after.chars().count() < text.chars().count());
    assert!(out["dropped"].as_u64().unwrap() > 0, "{out}");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Convert to Point Text"));
}

#[test]
fn fitting_box_keeps_every_character() {
    let mut s = crate::session();
    let text = "Short";
    let id = paragraph_box(&mut s, text, 400.0, 200.0);
    let out = s.execute("type.convertToPointText", json!({})).unwrap();
    assert_eq!(text_of(&s, id), text);
    assert_eq!(out["dropped"].as_u64().unwrap_or(0), 0, "{out}");
}
