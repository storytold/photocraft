use photocraft_doc::{
    LayerContent, LayerId, TextLayer,
    text::{CharStyle, ListStyle, Numbering, ParagraphRun, ParagraphStyle, TextRun, TextShape},
};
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

#[test]
fn a_list_item_still_fits_one_line_in_its_new_box() {
    // In a box a list's text starts further from its marker (#31460); narrow type needs that most.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    let result = s.execute("type.create", json!({"x": 100, "y": 200, "text": "One list item long enough to hang", "size": 48})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    s.execute("type.setStyle", json!({"horizontalScale": 30, "list": "numbered"})).unwrap();
    s.execute("type.convertToParagraphText", json!({})).unwrap();
    let (paragraph, _) = text_and_ink(&s, id);
    assert!(paragraph.paragraphs.iter().all(|p| p.style.list.is_some()));
    let after = super::layout_at(72.0, paragraph);
    assert!(after.clusters[0].x > 48.0, "the text starts at the distance it has in a box");
    assert_eq!(after.lines.len(), 1);
    // A wrapped line would be cut by the box, not counted.
    assert!(!after.overflows(&paragraph.text), "the new box must keep the whole item");
}

/// A one-paragraph list item of 48 pt text whose first 4 bytes have the horizontal scale `first` and the rest `rest`.
fn item(list: ListStyle, first: f32, rest: f32) -> TextLayer {
    let text = "One list item long enough to hang";
    let style = |scale| CharStyle { size_pt: 48.0, horizontal_scale: scale, ..Default::default() };
    TextLayer {
        runs: vec![TextRun { len: 4, style: style(first) }, TextRun { len: text.len() - 4, style: style(rest) }],
        paragraphs: vec![ParagraphRun { len: text.len(), style: ParagraphStyle { list: Some(list), ..Default::default() } }],
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn a_list_item_of_mixed_scales_still_fits_one_line_in_its_new_box() {
    // Lines break at the largest scale of the item, not at the scale each run is drawn at.
    let mut t = item(ListStyle::numbered(Numbering::Decimal, "."), 1.0, 0.5);
    super::point_to_box(&mut t, 72.0, true);
    let after = super::layout_at(72.0, &t);
    assert_eq!(after.lines.len(), 1);
    assert!(!after.overflows(&t.text), "the new box must keep the whole item");
}

#[test]
fn a_nested_list_item_gets_the_box_it_had_before() {
    // A nested item's lines do not hang, so its text keeps its place and the box its width.
    let mut nested = item(ListStyle { tier: 1, ..ListStyle::numbered(Numbering::Decimal, ".") }, 1.0, 1.0);
    let mut plain = nested.clone();
    super::point_to_box(&mut nested, 72.0, true);
    super::point_to_box(&mut plain, 72.0, false);
    assert_eq!(nested.shape, plain.shape);
}

/// `item` with `text` as its whole text, in one run.
fn item_with_text(text: &str, style: ParagraphStyle) -> TextLayer {
    let mut t = item(ListStyle::numbered(Numbering::Decimal, "."), 1.0, 1.0);
    t.runs = vec![TextRun { len: text.len(), style: t.runs[0].style.clone() }];
    t.paragraphs = vec![ParagraphRun { len: text.len(), style: ParagraphStyle { list: t.paragraphs[0].style.list.clone(), ..style } }];
    t.text = text.into();
    t
}

#[test]
fn a_list_item_whose_lines_do_not_hang_gets_the_box_it_had_before() {
    // Text that starts right to left, and a negative first-line indent over a tab, keep their lines
    // where they are in a box (Para::hang_list), so conversion does not make room for a hang.
    let cases = [
        item_with_text("שלום עולם שלום עולם", ParagraphStyle::default()),
        item_with_text("One\tlist item long enough to hang", ParagraphStyle { start_indent_pt: 20.0, first_line_indent_pt: -20.0, ..Default::default() }),
    ];
    for mut hung in cases {
        let mut plain = hung.clone();
        super::point_to_box(&mut hung, 72.0, true);
        super::point_to_box(&mut plain, 72.0, false);
        assert_eq!(hung.shape, plain.shape, "{:?}", hung.text);
    }
}

#[test]
fn a_list_item_with_a_run_of_no_width_still_fits_one_line_in_its_new_box() {
    // A run at 0 % draws no width but lines still break on its shaped width at the largest scale.
    let mut t = item(ListStyle::numbered(Numbering::Decimal, "."), 0.0, 1.5);
    t.runs[0].len = 12;
    t.runs[1].len = t.text.len() - 12;
    super::point_to_box(&mut t, 72.0, true);
    let after = super::layout_at(72.0, &t);
    assert_eq!(after.lines.len(), 1);
    assert!(!after.overflows(&t.text), "the new box must keep the whole item");
}

#[test]
fn right_to_left_right_with_end_indent_keeps_its_widest_line_in_place() {
    let widest = |s: &Session, id: LayerId| {
        let (text, _) = text_and_ink(s, id);
        let l = super::layout_at(72.0, text);
        let line = l.lines.iter().max_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0))).unwrap();
        text.transform.m[4] + f64::from(line.x0)
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    let result = s.execute("type.create", json!({"x": 100, "y": 200, "text": "short\nA long second line", "font": "Inter", "size": 24})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    s.execute("type.setStyle", json!({"layer": id.0, "direction": "rtl", "align": "right", "endIndent": 30})).unwrap();
    let before = widest(&s, id);
    s.execute("type.convertToParagraphText", json!({"layer": id.0})).unwrap();
    assert!((widest(&s, id) - before).abs() < 0.05, "to a box, {} from {before}", widest(&s, id));
    assert_eq!(text_and_ink(&s, id).0.paragraphs[0].style.align, photocraft_doc::text::TextAlign::Right);
    s.execute("type.convertToPointText", json!({"layer": id.0})).unwrap();
    assert!((widest(&s, id) - before).abs() < 0.05, "to point text, {} from {before}", widest(&s, id));
}

#[test]
fn mixed_direction_first_right_to_left_right_keeps_wider_left_to_right_line_in_place() {
    let widest = |s: &Session, id: LayerId| {
        let (text, _) = text_and_ink(s, id);
        let l = super::layout_at(72.0, text);
        let line = l.lines.iter().max_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0))).unwrap();
        text.transform.m[4] + f64::from(line.x0)
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 640, "height": 480, "resolution": 72})).unwrap();
    let result = s.execute("type.create", json!({"x": 100, "y": 200, "text": "short\nA long second line", "font": "Inter", "size": 24})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    s.execute("type.setStyle", json!({"layer": id.0, "range": [0, 5], "direction": "rtl", "align": "right"})).unwrap();
    s.execute("type.setStyle", json!({"layer": id.0, "range": [6, 24], "direction": "ltr", "align": "right"})).unwrap();
    let before = widest(&s, id);
    s.execute("type.convertToParagraphText", json!({"layer": id.0})).unwrap();
    assert!((widest(&s, id) - before).abs() < 0.05, "to a box, {} from {before}", widest(&s, id));
}
