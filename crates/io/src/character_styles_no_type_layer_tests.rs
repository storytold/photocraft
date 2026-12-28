//! #27569: a PSD keeps the named type styles in the text data of its type layers. A document
//! without a type layer has no place for them, so the save says that they were not saved.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};
use photocraft_doc::{Document, Layer, LayerContent, Size, TextLayer};
use serde_json::json;

fn document(mode: ColorMode) -> Document {
    Document::new("t", Size::new(40, 30), mode, SampleType::U8)
}

fn add_character_style(doc: &mut Document) {
    let attrs = json!({"size_pt": 20.0}).as_object().unwrap().clone();
    doc.text_styles.character.push(CharacterStyleDef { id: 1, name: "Emphasis".into(), attrs, ..Default::default() });
}

fn add_paragraph_style(doc: &mut Document) {
    let para_attrs = json!({"align": "Center"}).as_object().unwrap().clone();
    doc.text_styles.paragraph.push(ParagraphStyleDef { id: 1, name: "Centered".into(), para_attrs, ..Default::default() });
}

fn add_type_layer(doc: &mut Document) {
    let style = CharStyle { font_family: "Inter".into(), ..Default::default() };
    let mut t = TextLayer { text: "Hi".into(), runs: vec![TextRun { len: 2, style }], ..Default::default() };
    t.sync_summary();
    doc.layers.push(Layer::new("Hi", LayerContent::Text(t)));
}

/// The warnings of a save as `name` that are about the document's type styles.
fn style_warnings(doc: &Document, name: &str) -> Vec<String> {
    let opts = crate::ExportOptions { tiff_layers: true, ..Default::default() };
    crate::export(doc, name, &opts).unwrap().warnings.into_iter().filter(|w| w.contains("styles")).collect()
}

/// Whether `warnings` is one warning, that `kind` styles were not saved.
fn is_not_saved(warnings: &[String], kind: &str) -> bool {
    matches!(warnings, [w] if w.starts_with(kind) && w.contains("not saved"))
}

#[test]
fn a_save_without_a_type_layer_says_which_styles_it_leaves_out() {
    for name in ["t.psd", "t.psb"] {
        let mut doc = document(ColorMode::Rgb);
        add_character_style(&mut doc);
        let w = style_warnings(&doc, name);
        assert!(is_not_saved(&w, "character styles"), "{name}: {w:?}");
        let mut doc = document(ColorMode::Rgb);
        add_paragraph_style(&mut doc);
        let w = style_warnings(&doc, name);
        assert!(is_not_saved(&w, "paragraph styles"), "{name}: {w:?}");
        add_character_style(&mut doc);
        assert_eq!(style_warnings(&doc, name).len(), 2, "{name}: one warning for each kind");
    }
}

/// Bitmap documents are written by a path of their own, and a layered TIFF holds PSD layer data.
#[test]
fn a_bitmap_psd_and_a_layered_tiff_say_it_too() {
    let mut doc = document(ColorMode::Bitmap);
    add_character_style(&mut doc);
    let w = style_warnings(&doc, "t.psd");
    assert!(is_not_saved(&w, "character styles"), "{w:?}");
    let mut doc = document(ColorMode::Rgb);
    add_character_style(&mut doc);
    for name in ["Lower", "Upper"] {
        doc.layers.push(Layer::new(name, LayerContent::Raster(photocraft_raster::Surface::new(doc.pixel_format()))));
    }
    let w = style_warnings(&doc, "t.tif");
    assert!(is_not_saved(&w, "character styles"), "{w:?}");
}

/// Bitmap and Multichannel files have no layer section: their type layers are not written.
#[test]
fn a_layerless_mode_with_a_type_layer_says_the_styles_are_not_saved() {
    for mode in [ColorMode::Bitmap, ColorMode::Multichannel] {
        let mut doc = document(mode);
        add_character_style(&mut doc);
        add_type_layer(&mut doc);
        let w = style_warnings(&doc, "t.psd");
        assert!(is_not_saved(&w, "character styles"), "{mode:?}: {w:?}");
    }
}

#[test]
fn a_save_after_the_last_type_layer_was_deleted_says_it() {
    let mut doc = document(ColorMode::Rgb);
    add_character_style(&mut doc);
    add_type_layer(&mut doc);
    let saved = crate::export(&doc, "t.psd", &crate::ExportOptions::default()).unwrap();
    let mut opened = crate::import("t.psd", &saved.bytes).unwrap().document;
    assert_eq!(opened.text_styles.character.len(), 1);
    opened.layers.clear();
    let w = style_warnings(&opened, "t.psd");
    assert!(is_not_saved(&w, "character styles"), "{w:?}");
}

#[test]
fn a_document_with_a_type_layer_keeps_its_styles_without_a_warning() {
    let mut doc = document(ColorMode::Rgb);
    add_character_style(&mut doc);
    add_paragraph_style(&mut doc);
    add_type_layer(&mut doc);
    assert!(style_warnings(&doc, "t.psd").is_empty());
    let saved = crate::export(&doc, "t.psd", &crate::ExportOptions::default()).unwrap();
    let back = crate::import("t.psd", &saved.bytes).unwrap().document.text_styles;
    assert_eq!((back.character[0].name.as_str(), back.paragraph[0].name.as_str()), ("Emphasis", "Centered"));
    assert_eq!(back.character[0].attrs, doc.text_styles.character[0].attrs);
}

#[test]
fn a_document_with_neither_styles_nor_type_layers_saves_without_a_warning() {
    let doc = document(ColorMode::Rgb);
    assert_eq!(crate::export(&doc, "t.psd", &crate::ExportOptions::default()).unwrap().warnings, Vec::<String>::new());
}
