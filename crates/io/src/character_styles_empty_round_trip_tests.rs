//! #27571: a character style holds after a PSD save and reopen what it set before, and nothing else.

use std::sync::Arc;

use craft_psd::descriptor::Value as D;
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_doc::text_styles::CharacterStyleDef;
use photocraft_doc::{Document, Layer, LayerContent, Size, TextLayer};
use photocraft_text::engine_data::{self, Value as E};
use photocraft_text::psd::{build_tysh, engine_data as read_engine_data, parse_tysh, write_tysh};
use serde_json::{Value, json};

/// Blue bold 48 pt text in a font other than the default.
fn blue_48_pt() -> CharStyle {
    CharStyle { font_family: "Arial".into(), weight: 700, size_pt: 48.0, color: Color::rgb(0.0, 0.0, 1.0), underline: true, ..Default::default() }
}

fn document(text: TextLayer) -> Document {
    let mut doc = Document::new("t", Size::new(400, 200), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = 72.0;
    doc.layers.push(Layer::new("text", LayerContent::Text(text)));
    doc
}

/// "plain styled" in `base`, "styled" in character style 1 of a document with `styles`, of which
/// each style's attributes are what `styles` gives.
fn styled_document(base: CharStyle, styles: &[(&str, Value)]) -> Document {
    let mut doc = document(TextLayer { text: "plain styled".into(), ..Default::default() });
    for (i, (name, attrs)) in styles.iter().enumerate() {
        doc.text_styles.character.push(CharacterStyleDef {
            id: i as u32 + 1,
            name: (*name).into(),
            attrs: attrs.as_object().unwrap().clone(),
            ..Default::default()
        });
    }
    let styled = photocraft_doc::text_styles::apply_attrs(&base, &doc.text_styles.character[0].attrs).unwrap();
    let Some(LayerContent::Text(t)) = doc.layers.first_mut().map(|l| &mut l.content) else { panic!("a type layer") };
    t.runs = vec![TextRun { len: 6, style: base }, TextRun { len: 6, style: CharStyle { style_sheet: Some(1), ..styled } }];
    t.sync_summary();
    doc
}

fn reopened(doc: &Document) -> Document {
    let saved = crate::export(doc, "t.psd", &crate::ExportOptions::default()).unwrap();
    crate::import("t.psd", &saved.bytes).unwrap().document
}

fn text(doc: &Document) -> &TextLayer {
    match &doc.layers[0].content {
        LayerContent::Text(t) => t,
        other => panic!("not type: {other:?}"),
    }
}

fn attrs(doc: &Document, name: &str) -> Value {
    Value::Object(doc.text_styles.character.iter().find(|d| d.name == name).unwrap_or_else(|| panic!("no style {name}")).attrs.clone())
}

#[test]
fn a_style_without_attributes_stays_empty() {
    for base in [CharStyle { font_family: "Inter".into(), ..Default::default() }, blue_48_pt()] {
        let back = reopened(&styled_document(base.clone(), &[("Empty", json!({}))]));
        assert_eq!(attrs(&back, "Empty"), json!({}), "next to {} pt {} text", base.size_pt, base.font_family);
    }
}

#[test]
fn a_style_gains_and_loses_no_attribute() {
    let styles = [
        ("Colour", json!({"color": Color::rgb(1.0, 0.0, 0.0)})),
        // The text's own size, colour and underline.
        ("Same as the text", json!({"size_pt": 48.0, "color": Color::rgb(0.0, 0.0, 1.0), "underline": true})),
        // The defaults: 12 pt, automatic leading, no underline.
        ("Same as the defaults", json!({"size_pt": 12.0, "leading_pt": null, "underline": false})),
        ("Other size", json!({"size_pt": 30.0, "leading_pt": 36.0, "caps": "AllCaps"})),
        ("Family", json!({"font_family": "Georgia"})),
        ("Weight", json!({"weight": 700})),
        ("Default family", json!({"font_family": "Inter"})),
        ("Alternates", json!({"features": [{"tag": "salt", "value": 1}]})),
    ];
    let back = reopened(&styled_document(blue_48_pt(), &styles));
    for (name, want) in &styles {
        assert_eq!(attrs(&back, name), *want, "{name}");
    }
}

/// One font name holds family, weight and slant, so the name alone does not tell which of them the
/// style sets, nor that a weight's family is the one of Basic Paragraph.
#[test]
fn a_style_keeps_exactly_the_font_attributes_it_sets() {
    let styles = [
        ("Weight", json!({"weight": 700})),
        ("Regular weight", json!({"weight": 400})),
        ("Upright", json!({"italic": false})),
        ("Slant", json!({"italic": true})),
        ("Family", json!({"font_family": "Verdana"})),
        ("Default family in bold", json!({"font_family": "Inter", "weight": 700})),
        ("Family, regular and upright", json!({"font_family": "Verdana", "weight": 400, "italic": false})),
    ];
    for basic in [json!({}), json!({"font_family": "Georgia"}), json!({"font_family": "Georgia", "postscript_name": "Georgia"})] {
        let mut doc = styled_document(blue_48_pt(), &styles);
        doc.text_styles.basic.char_attrs = basic.as_object().unwrap().clone();
        let mut back = reopened(&doc);
        for (name, want) in &styles {
            assert_eq!(attrs(&back, name), *want, "{name} on {basic}");
        }
        // The second save starts from the text data of the first.
        back = reopened(&back);
        for (name, want) in &styles {
            assert_eq!(attrs(&back, name), *want, "{name} on {basic}, saved again");
        }
    }
}

/// A style redefined from text sets every attribute, those equal to the text's and to the defaults too.
#[test]
fn a_style_that_sets_everything_keeps_everything() {
    let mut all = photocraft_doc::text_styles::char_attrs(&blue_48_pt());
    all.remove("postscript_name");
    let back = reopened(&styled_document(blue_48_pt(), &[("All", Value::Object(all.clone()))]));
    assert_eq!(attrs(&back, "All"), Value::Object(all));
}

#[test]
fn a_font_part_a_style_sets_at_its_default_value_is_kept() {
    // Next to bold Arial text (the weight and family differ from the style's) and next to default text.
    for base in [blue_48_pt(), CharStyle { font_family: "Inter".into(), italic: true, ..Default::default() }] {
        let styles = [
            ("Regular Georgia", json!({"font_family": "Georgia", "weight": 400, "italic": false})),
            ("Regular", json!({"weight": 400})),
            ("Upright", json!({"italic": false})),
            ("Bold", json!({"weight": 700})),
            ("Family", json!({"font_family": "Georgia"})),
        ];
        let back = reopened(&styled_document(base.clone(), &styles));
        for (name, want) in &styles {
            assert_eq!(attrs(&back, name), *want, "{name} next to {} text", base.font_family);
        }
    }
}

/// The PostScript name itself is not kept, so the style comes back with the font it names.
#[test]
fn a_postscript_name_keeps_the_font_it_names() {
    let styles = [
        ("Face", json!({"postscript_name": "Georgia-Bold"})),
        ("Face and weight", json!({"postscript_name": "Georgia-Bold", "weight": 700})),
        ("Default face", json!({"postscript_name": "Inter-Regular"})),
        ("Regular face", json!({"postscript_name": "Georgia-Regular"})),
        ("Default family, bold", json!({"postscript_name": "Inter-Bold", "weight": 700})),
        ("Italic face", json!({"postscript_name": "Georgia-Italic"})),
        // A face label alone names no font.
        ("Label", json!({"font_style": "Bold"})),
    ];
    // Next to bold text, a regular or upright face must not take its weight or slant from the text.
    for base in [blue_48_pt(), CharStyle { font_family: "Inter".into(), italic: true, ..Default::default() }] {
        let back = reopened(&styled_document(base.clone(), &styles));
        let georgia_bold = json!({"font_family": "Georgia", "weight": 700, "italic": false});
        for (name, want) in [
            ("Face", georgia_bold.clone()),
            ("Face and weight", georgia_bold),
            ("Default face", json!({"font_family": "Inter", "weight": 400, "italic": false})),
            ("Regular face", json!({"font_family": "Georgia", "weight": 400, "italic": false})),
            ("Default family, bold", json!({"font_family": "Inter", "weight": 700, "italic": false})),
            ("Italic face", json!({"font_family": "Georgia", "weight": 400, "italic": true})),
            ("Label", json!({})),
        ] {
            assert_eq!(attrs(&back, name), want, "{name} next to {} text", base.font_family);
        }
    }
}

#[test]
fn a_second_save_and_reopen_changes_nothing_more() {
    let styles = [("Empty", json!({})), ("Size", json!({"size_pt": 48.0})), ("Font", json!({"font_family": "Georgia", "weight": 700}))];
    let first = reopened(&styled_document(blue_48_pt(), &styles));
    let second = reopened(&first);
    assert_eq!(second.text_styles, first.text_styles);
    assert_eq!(text(&second).runs, text(&first).runs);
}

/// What each byte of the text looks like: its run's style without the style reference, and without
/// the PostScript font name, which a file always gives.
fn looks(doc: &Document) -> Vec<CharStyle> {
    let look = |r: &TextRun| CharStyle { style_sheet: None, postscript_name: None, ..r.style.clone() };
    text(doc).runs.iter().flat_map(|r| std::iter::repeat_n(look(r), r.len)).collect()
}

#[test]
fn text_in_a_style_looks_the_same_after_the_round_trip() {
    for style in [json!({}), json!({"color": Color::rgb(1.0, 0.0, 0.0)}), json!({"size_pt": 20.0, "underline": false})] {
        let doc = styled_document(blue_48_pt(), &[("Style", style.clone())]);
        assert_eq!(looks(&reopened(&doc)), looks(&doc), "{style}");
    }
}

/// `text` 48 pt with `leading_pt`, in a file whose one named sheet is `sheet`, given the normal
/// sheet's data; the attributes the style is read with.
fn attrs_read_from(leading_pt: Option<f32>, sheet: impl FnOnce(&E) -> E) -> Value {
    attrs_read_next_to(CharStyle { font_family: "Inter".into(), size_pt: 48.0, leading_pt, ..Default::default() }, sheet)
}

/// As [`attrs_read_from`], with the text in `style`.
fn attrs_read_next_to(style: CharStyle, sheet: impl FnOnce(&E) -> E) -> Value {
    let mut t = TextLayer { text: "text".into(), ..Default::default() };
    t.runs = vec![TextRun { len: 4, style }];
    t.sync_summary();
    let mut tysh = parse_tysh(&build_tysh(&t, 72.0, None).unwrap()).unwrap();
    let mut engine = read_engine_data(&tysh.text).unwrap();
    let sheets = engine.get_mut("ResourceDict").unwrap().get_mut("StyleSheetSet").unwrap();
    let E::Array(set) = sheets else { panic!("a list of sheets") };
    let named = sheet(set[0].get("StyleSheetData").unwrap());
    set.push(named);
    let item = tysh.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap();
    item.1 = D::RawData(engine_data::write(&engine));
    t.psd_raw = Some(Arc::new(write_tysh(&tysh).unwrap()));
    let mut doc = document(t);
    crate::text_styles_map::import(&mut doc);
    attrs(&doc, "Named")
}

fn named_sheet(data: E, parent: Option<i64>) -> E {
    let mut s = E::dict();
    s.set("Name", E::String("Named".into()));
    if let Some(parent) = parent {
        s.set("Parent", E::Int(parent));
    }
    s.set("StyleSheetData", data);
    s
}

/// Only our own entry says what a style sets. A sheet without it, whole or in part, is one of an
/// earlier version or of another application and is still read as what differs from the normal sheet.
#[test]
fn sheets_that_do_not_name_the_set_attributes_are_read_as_before() {
    let complete = attrs_read_from(None, |normal| {
        let mut data = normal.clone();
        data.set("FontSize", E::Real(12.0));
        named_sheet(data, Some(0))
    });
    assert_eq!(complete, json!({"size_pt": 12.0}));
    for parent in [None, Some(0)] {
        let other = attrs_read_from(Some(60.0), |_| {
            let mut data = E::dict();
            data.set("FontSize", E::Real(48.0));
            data.set("Leading", E::Real(30.0));
            data.set("Underline", E::Bool(true));
            named_sheet(data, parent)
        });
        assert_eq!(other, json!({"leading_pt": 30.0, "underline": true}), "parent {parent:?}");
    }
}

/// "Not automatic" with no value names no leading: it is read as before, as what differs from the normal sheet.
#[test]
fn a_manual_leading_without_a_value_is_read_as_before() {
    let read = attrs_read_from(Some(60.0), |_| {
        let mut data = E::dict();
        data.set("AutoLeading", E::Bool(false));
        data.set("Underline", E::Bool(true));
        named_sheet(data, Some(0))
    });
    assert_eq!(read, json!({"underline": true}));
}

/// A sheet holds kerning as on or off. Optical must not come back as a style that sets Metrics.
#[test]
fn optical_kerning_does_not_come_back_as_another_mode() {
    let styles = [("Optical", json!({"kerning": "Optical", "size_pt": 30.0})), ("Off", json!({"kerning": "Off"})), ("Metrics", json!({"kerning": "Metrics"}))];
    let back = reopened(&styled_document(blue_48_pt(), &styles));
    assert_eq!(attrs(&back, "Optical"), json!({"size_pt": 30.0}));
    assert_eq!(attrs(&back, "Off"), styles[1].1);
    assert_eq!(attrs(&back, "Metrics"), styles[2].1);
}

/// A feature the normal sheet turns on is not one the style sets.
#[test]
fn a_style_does_not_take_the_features_of_the_normal_sheet() {
    let swash = CharStyle {
        font_family: "Inter".into(),
        size_pt: 48.0,
        features: vec![photocraft_doc::text::FontFeature { tag: "swsh".into(), value: 1 }],
        ..Default::default()
    };
    let read = attrs_read_next_to(swash, |_| {
        let mut data = E::dict();
        data.set("StylisticAlternates", E::Bool(true));
        let mut sheet = named_sheet(data, Some(0));
        sheet.set("PhotoCraftSetAttributes", E::Array(vec![E::String("features".into())]));
        sheet
    });
    assert_eq!(read, json!({"features": [{"tag": "salt", "value": 1}]}));
}
