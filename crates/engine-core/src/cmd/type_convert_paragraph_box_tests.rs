use photocraft_doc::{LayerContent, LayerId, TextLayer, text::TextShape};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn text_and_ink(s: &Session, id: LayerId) -> (&TextLayer, Rect) {
    let layer = s.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("expected text") };
    (text, layer.surface().unwrap().content_bounds())
}

fn convert(text: &str, size: u32) -> (f32, f64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    let result = s.execute("type.create", json!({"x": 100, "y": 200, "text": text, "font": "Arial", "size": size})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    let (point, before_ink) = text_and_ink(&s, id);
    let before = super::layout_at(72.0, point);
    let before_baseline = point.transform.m[5] + f64::from(before.lines[0].baseline);
    let [x0, top, x1, bottom] = before.bounds().unwrap();
    let expected_width = (x1 - x0).max(1.0) + (size as f32 * 0.5).max(4.0);

    s.execute("type.convertToParagraphText", json!({})).unwrap();
    let (paragraph, after_ink) = text_and_ink(&s, id);
    let TextShape::Box { width, height, .. } = paragraph.shape else { panic!("expected paragraph text") };
    let after = super::layout_at(72.0, paragraph);
    assert_eq!(paragraph.text, text);
    assert_eq!(after.lines.len(), before.lines.len());
    assert!(!after.overflows(text), "the new box must keep every line");
    assert!((width - expected_width).abs() < 1e-4);
    if before.lines.len() == 1 {
        let expected_height = (bottom - top).max(size as f32 * 1.2).max(after.lines[0].baseline);
        assert!((height - expected_height).abs() < 1e-4, "expected {expected_height}, got {height}");
    }
    let after_baseline = paragraph.transform.m[5] + f64::from(after.lines[0].baseline);
    assert!((after_baseline - before_baseline).abs() < 1e-4);
    assert_eq!(after_ink, before_ink);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Convert to Paragraph Text"));
    (height, paragraph.transform.m[5])
}

#[test]
fn converting_48_point_arial_uses_its_line_height() {
    let (height, y) = convert("Hello World", 48);
    let arial_available = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).has_family("Arial");
    if arial_available {
        assert!((height - 58.0).abs() <= 1.0, "height {height}");
        assert!((y - 165.63).abs() <= 1.0, "top {y}");
    } else {
        assert!(height >= 57.0, "the leading fits even with the fallback font: {height}");
    }
}

/// #31461: right-to-left Left text is set from the left as point text and from the right in a box:
/// the widest line stays where it is through both conversions, whatever paragraph it is in.
#[test]
fn right_to_left_text_keeps_its_widest_line_in_place() {
    // The x of the widest line in the document.
    let widest = |s: &Session, id: LayerId| {
        let (text, _) = text_and_ink(s, id);
        let l = super::layout_at(72.0, text);
        let line = l.lines.iter().max_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0))).unwrap();
        text.transform.m[4] + f64::from(line.x0)
    };
    for first in ["rtl", "ltr"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
        let result = s.execute("type.create", json!({"x": 100, "y": 200, "text": "short\nA long second line", "font": "Inter", "size": 24})).unwrap();
        let id = LayerId(result["layer"].as_u64().unwrap());
        s.execute("type.setStyle", json!({"layer": id.0, "range": [0, 5], "direction": first})).unwrap();
        s.execute("type.setStyle", json!({"layer": id.0, "range": [6, 24], "direction": "rtl", "startIndent": 30})).unwrap();
        let before = widest(&s, id);
        s.execute("type.convertToParagraphText", json!({"layer": id.0})).unwrap();
        assert!((widest(&s, id) - before).abs() < 0.05, "{first}: to a box, {} from {before}", widest(&s, id));
        // A wider box has free room left of the line.
        s.execute("type.edit", json!({"layer": id.0, "box": [0, 0, 500, 200]})).unwrap();
        let before = widest(&s, id);
        s.execute("type.convertToPointText", json!({"layer": id.0})).unwrap();
        assert!((widest(&s, id) - before).abs() < 0.05, "{first}: to point text, {} from {before}", widest(&s, id));
    }
    // A paragraph that wraps before the widest line gets returns of its own.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    let text = "Hamburgefon Hamburgefon\nWWWWWWWWW";
    let result = s.execute("type.create", json!({"box": [20, 20, 260, 200], "text": text, "font": "Inter", "size": 24})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    s.execute("type.setStyle", json!({"layer": id.0, "range": [24, 33], "direction": "rtl", "startIndent": 20})).unwrap();
    assert_eq!(super::layout_at(72.0, text_and_ink(&s, id).0).lines.len(), 3, "the first paragraph wraps");
    let before = widest(&s, id);
    s.execute("type.convertToPointText", json!({"layer": id.0})).unwrap();
    assert!((widest(&s, id) - before).abs() < 0.05, "wrapped: {} from {before}", widest(&s, id));
}

#[test]
fn smaller_text_gets_a_shorter_box_and_multiline_text_still_fits() {
    let (single, _) = convert("Hello World", 48);
    let (small, _) = convert("Hello World", 24);
    let (multiline, _) = convert("Hello World\nThird?\nA final line", 48);
    assert!(small < single && single < multiline, "{small}, {single}, {multiline}");
}
