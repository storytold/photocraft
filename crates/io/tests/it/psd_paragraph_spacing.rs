//! #29156: a document saved before paragraphs kept their word spacing, letter spacing and glyph scaling has the
//! ranges only in the type layer's kept `TySh` and the document's kept shared text block. Opening it takes them from
//! there, so a PSD saved without an edit keeps the file's own values.

use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, SpacingRange, TextRun};
use photocraft_doc::{Document, Layer, LayerContent, TextLayer};
use photocraft_format::zip::{ZipReader, ZipWriter};

const RANGE_KEYS: [&str; 3] = ["word_spacing", "letter_spacing", "glyph_scaling"];

/// A type layer with ranges that differ from every default, as a PSD stores them.
fn document() -> Document {
    let text = "Extraordinary international communication";
    let style = ParagraphStyle {
        word_spacing: SpacingRange::new(0.5, 0.9, 2.0),
        letter_spacing: SpacingRange::new(-0.02, 0.01, 0.05),
        glyph_scaling: SpacingRange::new(0.9, 1.0, 1.1),
        // Written to the shared text block, which then holds the ranges too.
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
    let mut doc = Document::new("s", photocraft_geom::Size::new(240, 80), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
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
    let bytes = photocraft_io::export(doc, "s.psd", &Default::default()).unwrap().bytes;
    photocraft_io::import("s.psd", &bytes).unwrap().document
}

/// `doc` as a build from before the ranges saved it: no marker on its type layers, and no ranges in their paragraphs.
fn saved_before_the_ranges(doc: &Document) -> Vec<u8> {
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let r = ZipReader::new(&bytes).unwrap();
    let mut z = ZipWriter::new();
    for e in &r.entries {
        let mut data = r.read(e, usize::MAX).unwrap();
        if e.name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let text = manifest["document"]["layers"][0]["content"].as_object_mut().expect("a type layer");
            assert_eq!(text.remove("paragraph_spacing"), Some(true.into()), "saved type layers carry the marker");
            for run in text["paragraphs"].as_array_mut().unwrap() {
                for key in RANGE_KEYS {
                    assert!(run["style"].as_object_mut().unwrap().remove(key).is_some(), "{key}");
                }
            }
            data = serde_json::to_vec(&manifest).unwrap();
        }
        z.add(&e.name, &data).unwrap();
    }
    z.finish().unwrap()
}

fn ranges(t: &TextLayer) -> Vec<(usize, [SpacingRange; 3])> {
    t.paragraph_runs().iter().map(|r| (r.len, [r.style.word_spacing, r.style.letter_spacing, r.style.glyph_scaling])).collect()
}

#[test]
fn a_document_from_before_the_ranges_takes_them_from_its_kept_type_data() {
    let file = through_psd(&document());
    let wanted = ranges(text_of(&file));
    assert_eq!(wanted[0].1[0], SpacingRange::new(0.5, 0.9, 2.0), "the PSD holds the ranges");
    assert!(file.metadata.psd_global_blocks.iter().any(|b| &b.1 == b"Txt2"));

    // A document saved now keeps its paragraphs as they are.
    let now = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&file, &Default::default()).unwrap()).unwrap();
    assert_eq!(ranges(text_of(&now)), wanted);

    let old = photocraft_format::load_from_bytes(&saved_before_the_ranges(&file)).unwrap();
    assert_eq!(ranges(text_of(&old)), wanted, "the model has the file's ranges, not the defaults");

    // Without an edit the PSD export keeps them, and so does an edit that rebuilds the layer's type data.
    assert_eq!(ranges(text_of(&through_psd(&old))), wanted);
    let mut edited = old.clone();
    let LayerContent::Text(t) = &mut edited.layers[0].content else { unreachable!() };
    t.paragraphs[0].style.hyphenate = true;
    t.psd_raw = photocraft_text::psd::build_tysh(t, 72.0, None).map(std::sync::Arc::new);
    assert_eq!(ranges(text_of(&through_psd(&edited))), wanted);
}

/// `doc` as a build saved it after the paragraphs held their ranges but before the manifest marked them: the marker is
/// missing, the ranges are in the paragraphs.
fn saved_without_the_marker(doc: &Document) -> Vec<u8> {
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let r = ZipReader::new(&bytes).unwrap();
    let mut z = ZipWriter::new();
    for e in &r.entries {
        let mut data = r.read(e, usize::MAX).unwrap();
        if e.name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let text = manifest["document"]["layers"][0]["content"].as_object_mut().expect("a type layer");
            assert_eq!(text.remove("paragraph_spacing"), Some(true.into()), "saved type layers carry the marker");
            data = serde_json::to_vec(&manifest).unwrap();
        }
        z.add(&e.name, &data).unwrap();
    }
    z.finish().unwrap()
}

/// Ranges the user changed after the import are in the paragraphs and the layer's rebuilt type data, while the kept
/// shared text block still holds the file's. Without the marker they are still the layer's own.
#[test]
fn ranges_saved_without_the_marker_are_not_read_back_from_the_stale_kept_data() {
    let mut edited = through_psd(&document());
    let imported = ranges(text_of(&edited));
    assert!(edited.metadata.psd_global_blocks.iter().any(|b| &b.1 == b"Txt2"));
    let LayerContent::Text(t) = &mut edited.layers[0].content else { unreachable!() };
    t.paragraphs[0].style.word_spacing = SpacingRange::new(0.6, 1.4, 1.8);
    t.psd_raw = photocraft_text::psd::build_tysh(t, 72.0, None).map(std::sync::Arc::new);
    let wanted = ranges(text_of(&edited));
    assert_ne!(wanted, imported);

    let old = photocraft_format::load_from_bytes(&saved_without_the_marker(&edited)).unwrap();
    assert_eq!(ranges(text_of(&old)), wanted, "the saved ranges stay");
    assert_eq!(ranges(text_of(&through_psd(&old))), wanted, "and so do those of the export");
}

/// A layer with no paragraphs (the default one) gets the ranges of its kept data as well.
#[test]
fn a_layer_without_paragraphs_takes_the_ranges_of_its_kept_data() {
    let mut file = through_psd(&document());
    let wanted = ranges(text_of(&file));
    let LayerContent::Text(t) = &mut file.layers[0].content else { unreachable!() };
    t.paragraphs.clear();
    let old = photocraft_format::load_from_bytes(&saved_before_the_ranges_without_paragraphs(&file)).unwrap();
    assert_eq!(ranges(text_of(&old)), wanted);
}

/// Like [`saved_before_the_ranges`], for a layer whose paragraphs list is empty.
fn saved_before_the_ranges_without_paragraphs(doc: &Document) -> Vec<u8> {
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let r = ZipReader::new(&bytes).unwrap();
    let mut z = ZipWriter::new();
    for e in &r.entries {
        let mut data = r.read(e, usize::MAX).unwrap();
        if e.name == "manifest.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let text = manifest["document"]["layers"][0]["content"].as_object_mut().expect("a type layer");
            assert_eq!(text.remove("paragraph_spacing"), Some(true.into()));
            assert!(text["paragraphs"].as_array().unwrap().is_empty());
            data = serde_json::to_vec(&manifest).unwrap();
        }
        z.add(&e.name, &data).unwrap();
    }
    z.finish().unwrap()
}
