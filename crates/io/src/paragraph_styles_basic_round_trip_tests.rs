//! #31482: what Basic Paragraph sets is still set after a PSD save and reopen, and nothing else is.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::text::{ParagraphRun, TextAlign, TextRun};
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef, StyleAttrs, TextStyles};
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

/// The font, size, alignment and space after of the document's text; both sizes in 1/100 pt.
fn look(doc: &Document) -> (String, i32, TextAlign, i32) {
    let LayerContent::Text(t) = &doc.layers[0].content else { panic!("a type layer") };
    let (run, para) = (&t.runs[0].style, &t.paragraphs[0].style);
    let hundredths = |pt: f32| (pt * 100.0).round() as i32;
    (run.font_family.clone(), hundredths(run.size_pt), para.align, hundredths(para.space_after_pt))
}

#[test]
fn basic_paragraph_keeps_what_it_sets() {
    let mut styles = TextStyles::default();
    // Optical kerning, the direction and the list have no place in the sheets of the text data.
    styles.basic.char_attrs = attrs(json!({"size_pt": 30.0, "kerning": "Optical", "font_family": "Georgia"}));
    let bullets = json!({"marker": {"Bullet": {"marker": "*"}}, "tier": 0, "start": 1});
    styles.basic.para_attrs = attrs(json!({"align": "Center", "direction": "Rtl", "list": bullets}));
    let numbers = json!({"marker": {"Numbered": {"numbering": "Decimal", "suffix": "."}}, "tier": 1, "start": 2});
    let mut named = styles.clone();
    for (id, name, para_attrs) in [
        (1, "Inherits", json!({})),
        (2, "Left", json!({"align": "Left", "direction": "Ltr", "list": null, "space_after_pt": 36.0})),
        (3, "Numbered", json!({"list": numbers})),
    ] {
        named.paragraph.push(ParagraphStyleDef { id, name: name.into(), para_attrs: attrs(para_attrs), ..Default::default() });
    }
    // The default size, which is not the one of Basic Paragraph here.
    named.paragraph[1].char_attrs = attrs(json!({"size_pt": 12.0}));
    for (styles, para) in [(styles, None), (named, Some(2))] {
        let doc = document(styles, para);
        let once = reopened(&doc);
        // The second save starts from the text data of the first.
        for back in [&once, &reopened(&once)] {
            assert_eq!(back.text_styles.basic, doc.text_styles.basic);
            assert_eq!(back.text_styles.paragraph.len(), doc.text_styles.paragraph.len());
            for def in &back.text_styles.paragraph {
                // One that sets nothing goes on following Basic Paragraph; Left and 12 pt stay set over it.
                assert_eq!(Some(def), doc.text_styles.para_style(def.id));
            }
            assert_eq!(look(back), look(&doc));
        }
    }
}

/// A named style that names a face comes back without the name, so Basic Paragraph's must not take its place.
#[test]
fn the_face_name_of_basic_paragraph_does_not_replace_a_styles_font() {
    let font = |name: &str| attrs(json!({"font_family": name, "postscript_name": name}));
    let mut styles = TextStyles::default();
    // The name alone is all that is set, and stays so.
    styles.basic.char_attrs = attrs(json!({"postscript_name": "Georgia-Bold"}));
    styles.paragraph.push(ParagraphStyleDef { id: 1, name: "Verdana".into(), char_attrs: font("Verdana"), ..Default::default() });
    styles.paragraph.push(ParagraphStyleDef { id: 2, name: "Size".into(), char_attrs: attrs(json!({"size_pt": 30.0})), ..Default::default() });
    // One that says it has no face name, and one that takes Basic Paragraph's next to a whole font.
    let (none, whole) = (json!({"font_family": "Verdana", "postscript_name": null}), json!({"font_family": "Arial", "weight": 400, "italic": false}));
    styles.paragraph.push(ParagraphStyleDef { id: 3, name: "None".into(), char_attrs: attrs(none), ..Default::default() });
    styles.paragraph.push(ParagraphStyleDef { id: 4, name: "Whole".into(), char_attrs: attrs(whole), ..Default::default() });
    styles.character.push(CharacterStyleDef { id: 1, name: "Arial".into(), attrs: font("Arial") });
    let saved = crate::export(&document(styles.clone(), None), "t.psd", &crate::ExportOptions::default()).unwrap();
    let once = crate::import("t.psd", &saved.bytes).unwrap().document;
    // Loading the character styles of the file gives the ones opening it gives, with the reset of the face name.
    assert_eq!(crate::text_styles_map::character_styles_of_bytes(saved.bytes).unwrap(), once.text_styles.character);
    for back in [&once.text_styles, &reopened(&once).text_styles] {
        assert_eq!(back.basic, styles.basic);
        let font = |para, chr| {
            let style = back.resolve_char(para, chr, "Inter");
            (style.font_family, style.postscript_name)
        };
        assert_eq!(font(Some(1), None), ("Verdana".into(), None));
        assert_eq!(font(None, Some(1)), ("Arial".into(), None));
        assert_eq!(back.paragraph[1..], styles.paragraph[1..]);
    }
}

#[test]
fn an_unchanged_basic_paragraph_stays_without_attributes() {
    let mut doc = document(TextStyles::default(), None);
    assert_eq!(reopened(&doc).text_styles, TextStyles::default());
    // The normal sheet, 48 pt Georgia here, is not a change to it, next to a named style either.
    doc.text_styles.paragraph.push(ParagraphStyleDef { id: 1, name: "Named".into(), ..Default::default() });
    let back = reopened(&doc).text_styles;
    assert_eq!((back.basic, back.paragraph.len()), (TextStyles::default().basic, 1));
    doc.text_styles.paragraph.clear();
    // Also when the file it was opened from had some.
    doc.text_styles.basic.char_attrs = attrs(json!({"size_pt": 30.0}));
    let mut opened = reopened(&doc);
    assert!(!opened.text_styles.is_empty());
    // Without a type layer the file has no place for them, and the save says so.
    let empty = Document { layers: Vec::new().into(), ..opened.clone() };
    let warnings = crate::export(&empty, "t.psd", &crate::ExportOptions::default()).unwrap().warnings;
    assert!(warnings.iter().any(|w| w.starts_with("paragraph styles were not saved")), "{warnings:?}");
    opened.text_styles = TextStyles::default();
    assert_eq!(reopened(&opened).text_styles, TextStyles::default());
}

/// #34439: PSD stores scaled sizes cut to 5 decimals; 11 pt at 300 ppi is 45.83333, which used to
/// read back as 10.9999992 pt, so text that only follows Basic Paragraph showed an override after
/// reopening and a named 11 pt style drifted. Reading rounds back to 1/10000 pt.
#[test]
fn values_round_back_so_a_following_text_has_no_override_after_reopen() {
    let mut styles = TextStyles::default();
    styles.basic.char_attrs = attrs(json!({"size_pt": 11.0}));
    styles.basic.para_attrs = attrs(json!({"space_after_pt": 6.5}));
    styles.paragraph.push(ParagraphStyleDef { id: 1, name: "Eleven".into(), char_attrs: attrs(json!({"size_pt": 11.0})), ..Default::default() });
    let base = styles.resolve_char(None, None, "Inter");
    let mut t = TextLayer { text: "text".into(), runs: vec![TextRun { len: 4, style: base.clone() }], ..Default::default() };
    t.paragraphs = vec![ParagraphRun { len: 4, style: styles.resolve_para(None) }];
    t.sync_summary();
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 300.0;
    doc.text_styles = styles;
    doc.layers.push(Layer::new("text", LayerContent::Text(t)));
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 11.0, "the size reads back exactly 11 pt after one save");
    assert_eq!(back.paragraphs[0].style.space_after_pt, 6.5, "the space after reads back exactly 6.5 pt");
    // The PostScript face name is always added from the file's font list; ignore it here.
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
    assert!(
        once.text_styles.para_overrides(&back.paragraphs[0].style).is_empty(),
        "no paragraph override: {:?}",
        once.text_styles.para_overrides(&back.paragraphs[0].style)
    );
    // A named 11 pt style still says 11 pt after two saves.
    let twice = reopened(&once);
    let eleven = twice.text_styles.paragraph.iter().find(|d| d.name == "Eleven").expect("the named style");
    assert_eq!(eleven.char_attrs, attrs(json!({"size_pt": 11.0})), "the named style stays 11 pt: {:?}", eleven.char_attrs);
}

#[test]
fn unscaled_keys_keep_their_stored_precision_after_reopen() {
    let mut styles = TextStyles::default();
    styles.basic.char_attrs = attrs(json!({"font_family": "Georgia", "size_pt": 48.0, "horizontal_scale": 0.33333, "vertical_scale": 1.23456}));
    styles.basic.para_attrs = attrs(json!({"auto_leading": 1.23456}));
    let once = reopened(&document(styles, None));
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.horizontal_scale, 0.33333_f32);
    assert_eq!(back.runs[0].style.vertical_scale, 1.23456_f32);
    assert_eq!(back.paragraphs[0].style.auto_leading, 1.23456_f32);
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
    let para = once.text_styles.para_overrides(&back.paragraphs[0].style);
    assert!(para.is_empty(), "no paragraph override: {para:?}");
}

#[test]
fn a_four_decimal_size_at_72_ppi_keeps_its_precision_after_reopen() {
    let mut doc = document(TextStyles::default(), None);
    doc.resolution_dpi = 72.0;
    doc.text_styles.basic.char_attrs = attrs(json!({"size_pt": 512.0004}));
    let base = doc.text_styles.resolve_char(None, None, "Inter");
    let para = doc.text_styles.resolve_para(None);
    let LayerContent::Text(t) = &mut doc.layers[0].content else { panic!("a type layer") };
    t.runs[0].style = base;
    t.paragraphs[0].style = para;
    t.sync_summary();
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 512.0004_f32);
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
}

#[test]
fn a_four_decimal_size_at_300_ppi_keeps_its_precision_after_reopen() {
    let mut doc = document(TextStyles::default(), None);
    doc.text_styles.basic.char_attrs = attrs(json!({"size_pt": 512.0015}));
    let base = doc.text_styles.resolve_char(None, None, "Inter");
    let para = doc.text_styles.resolve_para(None);
    let LayerContent::Text(t) = &mut doc.layers[0].content else { panic!("a type layer") };
    t.runs[0].style = base;
    t.paragraphs[0].style = para;
    t.sync_summary();
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 512.0015_f32);
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
}

#[test]
fn a_four_decimal_size_at_16_ppi_keeps_its_precision_after_reopen() {
    let mut doc = document(TextStyles::default(), None);
    doc.resolution_dpi = 16.0;
    doc.text_styles.basic.char_attrs = attrs(json!({"size_pt": 512.0347}));
    let base = doc.text_styles.resolve_char(None, None, "Inter");
    let para = doc.text_styles.resolve_para(None);
    let LayerContent::Text(t) = &mut doc.layers[0].content else { panic!("a type layer") };
    t.runs[0].style = base;
    t.paragraphs[0].style = para;
    t.sync_summary();
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 512.0347_f32);
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
}

#[test]
fn higher_precision_basic_paragraph_values_match_the_saved_run_after_reopen() {
    let mut styles = TextStyles::default();
    styles.basic.char_attrs = attrs(json!({"size_pt": 11.00004}));
    styles.basic.para_attrs = attrs(json!({"space_after_pt": 6.00004}));
    let base = styles.resolve_char(None, None, "Inter");
    let para = styles.resolve_para(None);
    let mut t = TextLayer { text: "text".into(), runs: vec![TextRun { len: 4, style: base }], ..Default::default() };
    t.paragraphs = vec![ParagraphRun { len: 4, style: para }];
    t.sync_summary();
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 300.0;
    doc.text_styles = styles;
    doc.layers.push(Layer::new("text", LayerContent::Text(t)));
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 11.0);
    assert_eq!(back.paragraphs[0].style.space_after_pt, 6.0);
    assert_eq!(once.text_styles.basic.char_attrs.get("size_pt"), Some(&json!(11.0)));
    assert_eq!(once.text_styles.basic.para_attrs.get("space_after_pt"), Some(&json!(6.0)));
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
    let para_overrides = once.text_styles.para_overrides(&back.paragraphs[0].style);
    assert!(para_overrides.is_empty(), "no paragraph override: {para_overrides:?}");
}

#[test]
fn five_decimal_boundary_basic_paragraph_size_matches_the_saved_run_after_reopen() {
    let mut styles = TextStyles::default();
    styles.basic.char_attrs = attrs(json!({"size_pt": 512.00015}));
    let base = styles.resolve_char(None, None, "Inter");
    let para = styles.resolve_para(None);
    let mut t = TextLayer { text: "text".into(), runs: vec![TextRun { len: 4, style: base }], ..Default::default() };
    t.paragraphs = vec![ParagraphRun { len: 4, style: para }];
    t.sync_summary();
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 300.0;
    doc.text_styles = styles;
    doc.layers.push(Layer::new("text", LayerContent::Text(t)));
    let once = reopened(&doc);
    let LayerContent::Text(back) = &once.layers[0].content else { panic!("a type layer") };
    assert_eq!(back.runs[0].style.size_pt, 512.0001_f32);
    assert_eq!(once.text_styles.basic.char_attrs.get("size_pt"), Some(&json!(512.0001)));
    let mut run = back.runs[0].style.clone();
    run.postscript_name = None;
    let chr = once.text_styles.char_overrides(&run, None, "Inter");
    assert!(chr.is_empty(), "no character override: {chr:?}");
}
