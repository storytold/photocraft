//! #31481: a paragraph style holds after a PSD save and reopen the character and paragraph
//! attributes it set before, and nothing else.

use std::sync::Arc;

use craft_psd::descriptor::Value as D;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::text::{CharStyle, FontFeature, ParagraphRun, TextRun};
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef, TextStyles};
use photocraft_doc::{Document, Layer, LayerContent, Size, TextLayer};
use photocraft_text::engine_data::{self, Value as E};
use photocraft_text::psd::{engine_data as read_engine_data, parse_tysh, write_tysh};
use serde_json::{Value, json};

/// "plain styled", all of it in the paragraph style 1: "plain " with attributes of its own,
/// "styled" in the character style "Loud".
fn document(paragraph: &[(&str, Value, Value)]) -> Document {
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 72.0;
    doc.text_styles.character.push(CharacterStyleDef { id: 1, name: "Loud".into(), attrs: object(&json!({"underline": true})), ..Default::default() });
    for (i, (name, chars, para)) in paragraph.iter().enumerate() {
        let def = ParagraphStyleDef { id: i as u32 + 1, name: (*name).into(), para_attrs: object(para), char_attrs: object(chars) };
        doc.text_styles.paragraph.push(def);
    }
    let own = CharStyle { font_family: "Arial".into(), weight: 700, size_pt: 48.0, color: Color::rgb(0.0, 0.0, 1.0), ..Default::default() };
    let styled = doc.text_styles.resolve_char(Some(1), Some(1), "Inter");
    let mut text = TextLayer { text: "plain styled".into(), ..Default::default() };
    text.runs = vec![TextRun { len: 6, style: own }, TextRun { len: 6, style: styled }];
    text.paragraphs = vec![ParagraphRun { len: 12, style: doc.text_styles.resolve_para(Some(1)) }];
    text.sync_summary();
    doc.layers.push(Layer::new("text", LayerContent::Text(text)));
    doc
}

fn object(v: &Value) -> serde_json::Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn reopened(doc: &Document) -> Document {
    let saved = crate::export(doc, "t.psd", &crate::ExportOptions::default()).unwrap();
    crate::import("t.psd", &saved.bytes).unwrap().document
}

fn text(doc: &mut Document) -> &mut TextLayer {
    match &mut doc.layers[0].content {
        LayerContent::Text(t) => t,
        other => panic!("not type: {other:?}"),
    }
}

/// The runs without what a file always gives: the PostScript font name and, next to a feature such
/// as swashes, contextual alternates at their default (on).
fn looks(doc: &mut Document) -> Vec<TextRun> {
    let mut runs = text(doc).runs.clone();
    for run in &mut runs {
        run.style.postscript_name = None;
        run.style.features.retain(|f| (f.tag.as_str(), f.value) != ("calt", 1));
    }
    runs
}

fn assert_same_styles(got: &TextStyles, want: &TextStyles, when: &str) {
    assert_eq!(got.character, want.character, "{when}");
    assert_eq!(got.paragraph, want.paragraph, "{when}");
}

#[test]
fn a_paragraph_style_gains_and_loses_no_attribute() {
    let swash = json!([FontFeature { tag: "swsh".into(), value: 1 }]);
    let mut doc = document(&[
        ("Both", json!({"font_family": "Georgia", "size_pt": 28.0, "color": Color::rgb(1.0, 0.0, 0.0), "features": swash}), json!({"align": "Center"})),
        // The size, colour and font of the document's first text.
        ("As the text", json!({"font_family": "Arial", "weight": 700, "size_pt": 48.0, "color": Color::rgb(0.0, 0.0, 1.0)}), json!({})),
        // The defaults, set on purpose.
        ("As the defaults", json!({"size_pt": 12.0}), json!({"align": "Left", "hyphenate": false})),
        ("Paragraph only", json!({}), json!({"space_after_pt": 6.0})),
        ("Empty", json!({}), json!({})),
    ]);
    let mut first = reopened(&doc);
    assert_same_styles(&first.text_styles, &doc.text_styles, "saved once");
    // "plain " has no swashes, though its paragraph style sets them.
    assert_eq!(looks(&mut first), looks(&mut doc));
    assert_eq!(text(&mut first).paragraphs[0].style, text(&mut doc).paragraphs[0].style);
    // For other readers the paragraph names the same character sheet as its style, not the normal one.
    let engine = read_engine_data(&parse_tysh(text(&mut first).psd_raw.as_ref().unwrap()).unwrap().text).unwrap();
    let default_sheet = |sheet: &E| sheet.get("DefaultStyleSheet").and_then(E::as_i64).unwrap();
    let run = &engine.path(&["EngineDict", "ParagraphRun", "RunArray"]).and_then(E::as_array).unwrap()[0];
    let style = &engine.path(&["ResourceDict", "ParagraphSheetSet"]).and_then(E::as_array).unwrap()[1];
    assert_eq!(default_sheet(run.get("ParagraphSheet").unwrap()), default_sheet(style));
    assert_ne!(default_sheet(style), 0);
    let mut second = reopened(&first);
    assert_same_styles(&second.text_styles, &doc.text_styles, "saved twice");
    assert_eq!(looks(&mut second), looks(&mut first));
}

/// A run turns the features of the sheets off in the file, but Contextual Alternates are on unless
/// the run says off: the file must say so for other readers, not only after a reopen.
#[test]
fn a_run_without_contextual_alternates_writes_them_on() {
    let mut doc = document(&[("Calt", json!({"features": [FontFeature { tag: "calt".into(), value: 1 }]}), json!({}))]);
    let layer = text(&mut doc);
    let off = FontFeature { tag: "calt".into(), value: 0 };
    layer.runs = vec![TextRun { len: 4, style: CharStyle::default() }, TextRun { len: 8, style: CharStyle { features: vec![off], ..Default::default() } }];
    layer.sync_summary();
    let mut back = reopened(&doc);
    let engine = read_engine_data(&parse_tysh(text(&mut back).psd_raw.as_ref().unwrap()).unwrap().text).unwrap();
    let runs = engine.path(&["EngineDict", "StyleRun", "RunArray"]).and_then(E::as_array).unwrap();
    let calt = |run: &E| run.path(&["StyleSheet", "StyleSheetData", "ContextualLigatures"]).and_then(E::as_bool);
    let got: Vec<Option<bool>> = runs.iter().map(calt).collect();
    assert_eq!(got, [Some(true), Some(false)]);
}

/// Another application's paragraph sheet can name a character sheet, which has no entries of ours:
/// it stays a character style, and the paragraph style keeps what it gives.
#[test]
fn attributes_from_a_character_sheet_of_another_application_are_kept() {
    let mut doc = reopened(&document(&[("Title", json!({"size_pt": 28.0}), json!({"align": "Center"}))]));
    let layer = text(&mut doc);
    let mut tysh = parse_tysh(layer.psd_raw.as_ref().unwrap()).unwrap();
    let mut engine = read_engine_data(&tysh.text).unwrap();
    for key in ["StyleSheetSet", "ParagraphSheetSet"] {
        let Some(E::Array(sheets)) = engine.get_mut("ResourceDict").unwrap().get_mut(key) else { panic!("a list of sheets") };
        for sheet in sheets {
            let E::Dict(entries) = sheet else { panic!("a sheet") };
            entries.retain(|(k, _)| !k.starts_with("PhotoCraft"));
        }
    }
    tysh.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap().1 = D::RawData(engine_data::write(&engine));
    layer.psd_raw = Some(Arc::new(write_tysh(&tysh).unwrap()));
    doc.text_styles = TextStyles::default();
    crate::text_styles_map::import(&mut doc);
    let names: Vec<&str> = doc.text_styles.character.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Loud", "Title"]);
    let title = &doc.text_styles.paragraph[0];
    assert_eq!((Value::Object(title.char_attrs.clone()), Value::Object(title.para_attrs.clone())), (json!({"size_pt": 28.0}), json!({"align": "Center"})));
    assert_same_styles(&reopened(&doc).text_styles, &doc.text_styles, "saved here");
}
