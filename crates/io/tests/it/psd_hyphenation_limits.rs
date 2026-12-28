//! #29151: a document saved before paragraphs kept their hyphenation limits has the limits only in
//! the type layer's kept `TySh` and the document's kept shared text block. Opening it takes them
//! from there, so a PSD saved without an edit keeps the file's own values.

use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextRun};
use photocraft_doc::{Document, Layer, LayerContent, TextLayer};
use photocraft_format::zip::{ZipReader, ZipWriter};

const LIMIT_KEYS: [&str; 6] =
    ["hyphenate_word_size", "hyphenate_after_first", "hyphenate_before_last", "hyphenate_limit", "hyphenation_zone", "hyphenate_capitalized"];

/// A type layer with limits that differ from every default, as a PSD stores them.
fn document() -> Document {
    let text = "Extraordinary international communication";
    let style = ParagraphStyle {
        hyphenate: true,
        hyphenate_word_size: 9,
        hyphenate_after_first: 3,
        hyphenate_before_last: 4,
        hyphenate_limit: 5,
        hyphenation_zone: 12.5,
        hyphenate_capitalized: false,
        ..Default::default()
    };
    let mut t = TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style: CharStyle { font_family: "Inter".into(), size_pt: 14.0, ..Default::default() } }],
        paragraphs: vec![ParagraphRun { len: text.len(), style }],
        ..Default::default()
    };
    t.sync_summary();
    let mut doc = Document::new("h", photocraft_geom::Size::new(240, 80), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    photocraft_text::TextEngine::new().render_layer(&mut t, doc.resolution_dpi, doc.pixel_format());
    doc.layers.push(Layer::new("type", LayerContent::Text(t)));
    doc
}

fn text_of(doc: &Document) -> &TextLayer {
    let LayerContent::Text(t) = &doc.layers[0].content else { panic!("not text") };
    t
}

/// The PSD export of `doc`, opened again.
fn through_psd(doc: &Document) -> Document {
    let bytes = photocraft_io::export(doc, "h.psd", &Default::default()).unwrap().bytes;
    photocraft_io::import("h.psd", &bytes).unwrap().document
}

/// `doc` as a build from before the limits saved it (which had no hanging punctuation either).
fn saved_before_the_limits(doc: &Document) -> Vec<u8> {
    let mut keys = LIMIT_KEYS.to_vec();
    keys.push("hanging_punctuation");
    saved_without(doc, &["hyphenation_limits", "hanging_punctuation"], &keys)
}

/// `doc` as an older build saved it: its type layer has none of `markers`, its paragraphs none of `keys`.
fn saved_without(doc: &Document, markers: &[&str], keys: &[&str]) -> Vec<u8> {
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let r = ZipReader::new(&bytes).unwrap();
    let mut z = ZipWriter::new();
    for e in &r.entries {
        let mut data = r.read(e, usize::MAX).unwrap();
        if e.name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let text = manifest["document"]["layers"][0]["content"].as_object_mut().expect("a type layer");
            for marker in markers {
                assert_eq!(text.remove(*marker), Some(true.into()), "saved type layers carry {marker}");
            }
            for run in text["paragraphs"].as_array_mut().unwrap() {
                for key in keys {
                    assert!(run["style"].as_object_mut().unwrap().remove(*key).is_some(), "{key}");
                }
            }
            data = serde_json::to_vec(&manifest).unwrap();
        }
        z.add(&e.name, &data).unwrap();
    }
    z.finish().unwrap()
}

fn limits(t: &TextLayer) -> Vec<(usize, ParagraphStyle)> {
    t.paragraph_runs().iter().map(|r| (r.len, r.style.clone())).collect()
}

#[test]
fn a_document_from_before_the_limits_takes_them_from_its_kept_type_data() {
    let file = through_psd(&document());
    let wanted = limits(text_of(&file));
    assert_eq!(wanted[0].1.hyphenate_word_size, 9, "the PSD holds the limits");
    assert!(!wanted[0].1.hyphenate_capitalized, "and capitalized words, in the shared text block");
    assert!(file.metadata.psd_global_blocks.iter().any(|b| &b.1 == b"Txt2"));

    // A document saved now keeps its paragraphs as they are.
    let now = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&file, &Default::default()).unwrap()).unwrap();
    assert_eq!(limits(text_of(&now)), wanted);

    let old = photocraft_format::load_from_bytes(&saved_before_the_limits(&file)).unwrap();
    assert_eq!(limits(text_of(&old)), wanted, "the model has the file's limits, not the defaults");

    // Without an edit the PSD export keeps them, and so does an edit of the text elsewhere.
    assert_eq!(limits(text_of(&through_psd(&old))), wanted);
    let mut edited = old.clone();
    let LayerContent::Text(t) = &mut edited.layers[0].content else { unreachable!() };
    t.paragraphs[0].style.hyphenate = false;
    // An edit rebuilds the layer's type data from the model, where the Hyphenate switch is kept.
    t.psd_raw = photocraft_text::psd::build_tysh(t, 72.0, None).map(std::sync::Arc::new);
    let back = limits(text_of(&through_psd(&edited)));
    assert_eq!(back[0].1, ParagraphStyle { hyphenate: false, ..wanted[0].1.clone() });
}

/// The Hyphenate switch a layer had stays when the limits are taken from the file.
#[test]
fn the_switch_of_a_document_from_before_the_limits_stays() {
    let mut file = through_psd(&document());
    let LayerContent::Text(t) = &mut file.layers[0].content else { unreachable!() };
    t.paragraphs[0].style.hyphenate = false;
    let old = photocraft_format::load_from_bytes(&saved_before_the_limits(&file)).unwrap();
    let style = &text_of(&old).paragraph_runs()[0].style;
    assert!(!style.hyphenate);
    assert_eq!((style.hyphenate_word_size, style.hyphenation_zone, style.hyphenate_capitalized), (9, 12.5, false));
}

/// A release from before the limits rebuilt a layer's type data on a text edit but left the file's
/// shared text block, with its own text, as it was. Capitalized words are only in that block, so
/// the layer takes them from it when all its paragraphs agree.
#[test]
fn the_capitalized_words_setting_survives_a_text_edit_of_an_older_release() {
    let file = through_psd(&document());
    let wanted = limits(text_of(&file));
    assert!(!wanted[0].1.hyphenate_capitalized);

    let mut edited = file.clone();
    let LayerContent::Text(t) = &mut edited.layers[0].content else { unreachable!() };
    t.text.push('s');
    t.runs.last_mut().unwrap().len += 1;
    t.paragraphs.last_mut().unwrap().len += 1;
    t.psd_raw = photocraft_text::psd::build_tysh(t, 72.0, None).map(std::sync::Arc::new);
    let want = limits(text_of(&edited));

    let old = photocraft_format::load_from_bytes(&saved_before_the_limits(&edited)).unwrap();
    assert_eq!(limits(text_of(&old)), want);
    assert_eq!(limits(text_of(&through_psd(&old))), want, "an unedited export keeps them");
}

/// A layer with no paragraphs (the default one) gets the limits of its kept data as well.
#[test]
fn a_layer_without_paragraphs_takes_the_limits_of_its_kept_data() {
    let mut file = through_psd(&document());
    let wanted = limits(text_of(&file));
    let LayerContent::Text(t) = &mut file.layers[0].content else { unreachable!() };
    t.paragraphs.clear();
    let old = photocraft_format::load_from_bytes(&saved_before_the_limits(&file)).unwrap();
    let style = &text_of(&old).paragraph_runs()[0].style;
    assert_eq!(*style, ParagraphStyle { hyphenate: false, ..wanted[0].1.clone() });
}

/// #31472: a document saved before paragraphs kept hanging punctuation has it only in the layer's
/// type data. It loads with it, paragraph by paragraph, so an edit of the layer's formatting does
/// not turn it off in the exported PSD.
#[test]
fn an_edit_of_a_document_from_before_hanging_punctuation_keeps_it() {
    let hangs = |t: &TextLayer| t.paragraph_runs().iter().map(|r| (r.len, r.style.hanging_punctuation)).collect::<Vec<_>>();
    let mut doc = document();
    let LayerContent::Text(t) = &mut doc.layers[0].content else { unreachable!() };
    // The paragraphs differ in the setting, and in a limit.
    let first = t.text.find(' ').unwrap() + 1;
    t.text.replace_range(first - 1..first, "\n");
    let mut style = t.paragraphs[0].style.clone();
    style.hanging_punctuation = true;
    style.hyphenate_word_size = 7;
    t.paragraphs = vec![ParagraphRun { len: first, ..t.paragraphs[0].clone() }, ParagraphRun { len: t.text.len() - first, style }];
    let file = through_psd(&doc);
    let wanted = limits(text_of(&file));
    assert_eq!(hangs(text_of(&file)), [(first, false), (text_of(&file).text.len() - first, true)]);

    for bytes in [saved_without(&file, &["hanging_punctuation"], &["hanging_punctuation"]), saved_before_the_limits(&file)] {
        let mut old = photocraft_format::load_from_bytes(&bytes).unwrap();
        assert_eq!(limits(text_of(&old)), wanted);
        let LayerContent::Text(t) = &mut old.layers[0].content else { unreachable!() };
        t.runs[0].style.size_pt = 20.0;
        t.psd_raw = photocraft_text::psd::build_tysh(t, 72.0, None).map(std::sync::Arc::new);
        assert_eq!(hangs(text_of(&through_psd(&old))), hangs(text_of(&file)));
    }

    // Turned off since, it stays off.
    let mut off = file.clone();
    let LayerContent::Text(t) = &mut off.layers[0].content else { unreachable!() };
    t.paragraphs[1].style.hanging_punctuation = false;
    let now = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&off, &Default::default()).unwrap()).unwrap();
    assert!(hangs(text_of(&now)).iter().all(|h| !h.1));
}
