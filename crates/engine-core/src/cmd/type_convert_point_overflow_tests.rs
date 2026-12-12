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

/// Wrap positions can sit inside a multi-byte character once text is shaped (ß as SS): converting must not split one.
#[test]
fn multibyte_text_converts_without_splitting_a_character() {
    let mut s = crate::session();
    let text = "Große Straße weiß heiß Fuß Maß Grüße über Äpfel";
    for (width, height) in [(90.0, 30.0), (140.0, 60.0), (60.0, 400.0)] {
        let id = paragraph_box(&mut s, text, width, height);
        let out = s.execute("type.convertToPointText", json!({})).unwrap();
        let after = text_of(&s, id);
        assert!(!after.is_empty(), "{out}");
        assert!(after.chars().count() <= text.chars().count() + after.matches('\n').count(), "{after:?}");
    }
}

/// The hard returns come from the lines the box showed: converting an overflowing box gives as many lines as it showed.
#[test]
fn an_overflowing_box_converts_to_as_many_lines_as_it_showed() {
    let mut s = crate::session();
    let text = "Paragraph text that wraps over several lines in a box, and then some more words after it.";
    let id = paragraph_box(&mut s, text, 200.0, 70.0);
    let shown = {
        let st = s.active().unwrap();
        let LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("text") };
        photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(t, st.doc.resolution_dpi).lines.len()
    };
    assert!(shown >= 2, "the box shows several lines: {shown}");
    let out = s.execute("type.convertToPointText", json!({})).unwrap();
    assert!(out["dropped"].as_u64().unwrap() > 0, "{out}");
    assert_eq!(text_of(&s, id).split('\n').count(), shown, "one line per line the box showed");
}

/// Vertical type was not measured (#18341), so an overflowing vertical box converts as before: every character is kept.
#[test]
fn an_overflowing_vertical_box_keeps_every_character() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
    let text = "Vertical text that runs over several columns in a narrow box.";
    let r = s
        .execute(
            "type.create",
            json!({"x": 100.0, "y": 100.0, "text": text, "font": "Arial", "size": 24, "orientation": "vertical", "box": [100.0, 100.0, 30.0, 200.0]}),
        )
        .unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let overflows = {
        let st = s.active().unwrap();
        let LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("text") };
        let layout = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(t, st.doc.resolution_dpi);
        layout.vertical && layout.overflows(&t.text)
    };
    assert!(overflows, "the vertical box hides some of its text");
    let out = s.execute("type.convertToPointText", json!({})).unwrap();
    let kept: String = text_of(&s, id).chars().filter(|c| !c.is_whitespace()).collect();
    let all: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(kept, all, "{out}");
    assert_eq!(out["dropped"].as_u64().unwrap_or(0), 0, "{out}");
}

/// All caps shapes ß as SS. However narrow the box, converting keeps whole characters: what is left is the start of
/// the text, with hard returns where the box wrapped.
#[test]
fn all_caps_sharp_s_in_a_narrow_box_converts_to_whole_characters() {
    let text = "ßßßßßßßß";
    for width in (8..=60).step_by(2) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
        let r = s
            .execute(
                "type.create",
                json!({"x": 100.0, "y": 100.0, "text": text, "font": "Arial", "size": 24, "caps": "all", "box": [100.0, 100.0, width as f32, 30.0]}),
            )
            .unwrap();
        let id = LayerId(r["layer"].as_u64().unwrap());
        let out = s.execute("type.convertToPointText", json!({})).unwrap();
        let after = text_of(&s, id);
        let kept: String = after.chars().filter(|c| *c != '\n').collect();
        assert!(text.starts_with(&kept), "width {width}: {after:?} ({out})");
    }
}
