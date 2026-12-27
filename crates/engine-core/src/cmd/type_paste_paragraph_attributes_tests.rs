//! Paste Text Attributes applies the copied paragraph's attributes to the paragraphs the selection touches (#28246).

use photocraft_doc::text::{ParagraphRun, ParagraphStyle, TextAlign};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use super::paragraph_style_at;
use crate::Session;

const CMD: &str = "type.pasteTextAttributes";

fn create(s: &mut Session, text: &str) -> u64 {
    s.execute("type.create", json!({"text": text, "x": 40, "y": 30, "size": 12})).unwrap()["layer"].as_u64().unwrap()
}

fn text(s: &Session, id: u64) -> TextLayer {
    match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("expected a type layer, got {other:?}"),
    }
}

/// The styles of "First", "Second" and "Third".
fn paragraphs(s: &Session, id: u64) -> [ParagraphStyle; 3] {
    let t = text(s, id);
    [0, 6, 13].map(|at| paragraph_style_at(&t, at))
}

#[test]
fn copied_paragraph_attributes_go_to_every_paragraph_the_range_touches() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 120})).unwrap();
    let source = create(&mut s, "One\nTwo");
    let attributes =
        json!({"align": "center", "firstLineIndent": 7, "startIndent": 9, "endIndent": 15, "spaceBefore": 11, "spaceAfter": 13, "hyphenate": true});
    let mut first = attributes.clone();
    first["layer"] = json!(source);
    first["range"] = json!([0, 3]);
    // Not pasted: the list and auto leading.
    first["list"] = json!("bullet");
    first["autoLeading"] = json!(150);
    s.execute("type.setStyle", first).unwrap();
    s.execute("type.setStyle", json!({"layer": source, "range": [4, 7], "align": "right"})).unwrap();
    s.execute("type.setStyle", json!({"layer": source, "underline": true})).unwrap();

    let target = create(&mut s, "First\nSecond\nThird");
    let plain = ParagraphStyle::default();
    let pasted = ParagraphStyle {
        align: TextAlign::Center,
        first_line_indent_pt: 7.0,
        start_indent_pt: 9.0,
        end_indent_pt: 15.0,
        space_before_pt: 11.0,
        space_after_pt: 13.0,
        hyphenate: true,
        ..plain.clone()
    };
    let original = text(&s, target);

    // From inside "First" to inside "Second", copied from the middle of "One" on into "Two".
    s.execute(CMD, json!({"layer": target, "range": [3, 10], "fromLayer": source, "fromRange": [1, 6]})).unwrap();
    assert_eq!(paragraphs(&s, target), [pasted.clone(), pasted.clone(), plain.clone()]);
    let underlined: Vec<(usize, bool)> = text(&s, target).char_runs().iter().map(|r| (r.len, r.style.underline)).collect();
    assert_eq!(underlined, [(3, false), (7, true), (8, false)]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((text(&s, target).char_runs(), paragraphs(&s, target)), (original.char_runs(), [plain.clone(), plain.clone(), plain.clone()]));

    // A caret takes the paragraph attributes only, also given as parameters.
    let entries = |s: &Session| s.active().unwrap().history.entries().len();
    let before = entries(&s);
    let at_caret = json!({"layer": target, "range": [8, 8], "style": {"underline": true}, "paragraph": attributes});
    s.execute(CMD, at_caret.clone()).unwrap();
    assert_eq!(paragraphs(&s, target), [plain.clone(), pasted.clone(), plain]);
    assert_eq!(text(&s, target).char_runs(), original.char_runs());
    assert_eq!(entries(&s), before + 1);
    s.execute(CMD, at_caret).unwrap();
    assert_eq!(entries(&s), before + 1, "a paragraph that has the attributes already records no edit");

    // A paragraph-only paste over a range whose paragraphs have the attributes already records no edit either; one
    // that changes a paragraph records a single step.
    let center = json!({"align": "center"});
    let before = entries(&s);
    s.execute(CMD, json!({"layer": target, "range": [14, 17], "paragraph": center})).unwrap();
    assert_eq!(entries(&s), before + 1);
    s.execute(CMD, json!({"layer": target, "range": [14, 17], "paragraph": center})).unwrap();
    assert_eq!(entries(&s), before + 1, "a range over paragraphs that have the attributes records no edit");
    s.execute("edit.undo", json!({})).unwrap();

    // A caret in a paragraph whose runs differ is not skipped because the run at the caret has the attributes: the
    // edit styles the whole paragraph.
    let two_runs = create(&mut s, "AB");
    let centred = ParagraphStyle { align: TextAlign::Center, ..ParagraphStyle::default() };
    {
        let Some(LayerContent::Text(t)) = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(LayerId(two_runs)).map(|l| &mut l.content)
        else {
            panic!("type layer")
        };
        t.paragraphs = vec![ParagraphRun { len: 1, style: ParagraphStyle::default() }, ParagraphRun { len: 1, style: centred.clone() }];
    }
    let before = entries(&s);
    s.execute(CMD, json!({"layer": two_runs, "range": [1, 1], "paragraph": center})).unwrap();
    assert_eq!(entries(&s), before + 1);
    assert_eq!(paragraph_style_at(&text(&s, two_runs), 0), centred);

    // A caret over `layers` and a `fromLayer` that is not a type layer are refused before the command runs (so before
    // a floating selection drops), by the parameter check.
    let raster = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let refused = |s: &Session, p: Value| crate::cmd::type_cmds::check_params(s, CMD, &p).is_err();
    assert!(refused(&s, json!({"layers": [target], "range": [2, 2], "paragraph": center})));
    assert!(!refused(&s, json!({"layer": target, "range": [2, 2], "paragraph": center})));
    assert!(!refused(&s, json!({"layers": [target], "range": [2, 2]})));
    assert!(refused(&s, json!({"layer": target, "fromLayer": raster})));

    // A given key wins over the source layer's, the others still come from it.
    s.execute(CMD, json!({"layer": target, "range": [14, 14], "fromLayer": source, "paragraph": {"align": "right", "endIndent": null}})).unwrap();
    assert_eq!(paragraphs(&s, target)[2], ParagraphStyle { align: TextAlign::Right, ..pasted });

    // Attributes the paste does not carry, and values it cannot apply, are refused instead of ignored.
    for paragraph in [json!({"list": null}), json!({"align": "middle"}), json!({"startIndent": "9"}), Value::from(1)] {
        assert!(s.execute(CMD, json!({"layer": target, "paragraph": paragraph})).is_err(), "{paragraph}");
    }
}
