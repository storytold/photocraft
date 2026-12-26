//! #31482: what Basic Paragraph sets is still set after a PSD save and reopen, and nothing else is.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::text::{ParagraphRun, TextAlign, TextRun};
use photocraft_doc::text_styles::{ParagraphStyleDef, StyleAttrs, TextStyles};
use photocraft_doc::{Document, Layer, LayerContent, Size, TextLayer};
use serde_json::{Value, json};

fn attrs(v: Value) -> StyleAttrs {
    v.as_object().unwrap().clone()
}

/// A 300 ppi document with one paragraph of 48 pt Georgia in paragraph style `para` of `styles`.
fn document(styles: TextStyles, para: Option<u32>) -> Document {
    let mut style = styles.resolve_char(para, None, "Inter");
    (style.font_family, style.size_pt) = ("Georgia".into(), 48.0);
    let mut t = TextLayer { text: "text".into(), runs: vec![TextRun { len: 4, style }], ..Default::default() };
    t.paragraphs = vec![ParagraphRun { len: 4, style: styles.resolve_para(para) }];
    t.sync_summary();
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 300.0;
    doc.text_styles = styles;
    doc.layers.push(Layer::new("text", LayerContent::Text(t)));
    doc
}

fn reopened(doc: &Document) -> Document {
    let saved = crate::export(doc, "t.psd", &crate::ExportOptions::default()).unwrap();
    crate::import("t.psd", &saved.bytes).unwrap().document
}

/// The size and alignment the document's text has.
fn look(doc: &Document) -> (f32, TextAlign) {
    let LayerContent::Text(t) = &doc.layers[0].content else { panic!("a type layer") };
    (t.runs[0].style.size_pt.round(), t.paragraphs[0].style.align)
}

#[test]
fn basic_paragraph_keeps_what_it_sets() {
    let mut styles = TextStyles::default();
    // Optical kerning and the direction have no place in the sheets of the text data.
    styles.basic.char_attrs = attrs(json!({"size_pt": 30.0, "kerning": "Optical"}));
    styles.basic.para_attrs = attrs(json!({"align": "Center", "direction": "Rtl"}));
    let mut named = styles.clone();
    for (id, name, para_attrs) in [(1, "Inherits", json!({})), (2, "Left", json!({"align": "Left", "space_after_pt": 7.0}))] {
        named.paragraph.push(ParagraphStyleDef { id, name: name.into(), para_attrs: attrs(para_attrs), ..Default::default() });
    }
    for (styles, para) in [(styles, None), (named, Some(2))] {
        let doc = document(styles, para);
        let once = reopened(&doc);
        // The second save starts from the text data of the first.
        for back in [&once, &reopened(&once)] {
            assert_eq!(back.text_styles.basic, doc.text_styles.basic);
            assert_eq!(back.text_styles.paragraph.len(), doc.text_styles.paragraph.len());
            for def in &back.text_styles.paragraph {
                assert_eq!(back.text_styles.resolve_char(Some(def.id), None, "Inter").size_pt, 30.0, "{}", def.name);
                let align = doc.text_styles.resolve_para(Some(def.id)).align;
                assert_eq!(back.text_styles.resolve_para(Some(def.id)).align, align, "{}", def.name);
            }
            // A style that sets nothing goes on following Basic Paragraph.
            assert!(back.text_styles.paragraph.first().is_none_or(|def| def.para_attrs.is_empty()));
            assert_eq!(look(back), look(&doc));
        }
    }
}

#[test]
fn an_unchanged_basic_paragraph_stays_without_attributes() {
    let mut doc = document(TextStyles::default(), None);
    assert_eq!(reopened(&doc).text_styles, TextStyles::default());
    // Also when the file it was opened from had some.
    doc.text_styles.basic.char_attrs = attrs(json!({"size_pt": 30.0}));
    let mut opened = reopened(&doc);
    assert!(!opened.text_styles.is_empty());
    // Without a type layer the file has no place for them, and the save says so.
    let empty = Document { layers: Vec::new(), ..opened.clone() };
    let warnings = crate::export(&empty, "t.psd", &crate::ExportOptions::default()).unwrap().warnings;
    assert!(warnings.iter().any(|w| w.starts_with("paragraph styles were not saved")), "{warnings:?}");
    opened.text_styles = TextStyles::default();
    assert_eq!(reopened(&opened).text_styles, TextStyles::default());
}
