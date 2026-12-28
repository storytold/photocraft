//! Which adjustment kinds each Image › Mode entry discards from an RGB 8-bit document (#28454).

use super::*;

const ENTRIES: [&str; 5] = ["image.mode.grayscale", "image.mode.cmyk", "image.mode.lab", "image.mode.bits16", "image.mode.bits32"];

/// Measured in the reference application: the kind, and `x` where the entry of [`ENTRIES`] discards it.
const MEASURED: [(&str, &str); 17] = [
    ("brightnessContrast", "....."),
    ("vibrance", "xxx.x"),
    ("clarityDehaze", "xxx.x"),
    ("levels", ".xx.."),
    ("curves", ".xx.."),
    ("exposure", ".xx.."),
    ("hueSaturation", "xxx.."),
    ("colorBalance", "x.x.."),
    ("blackWhite", "xxx.."),
    ("photoFilter", "x...."),
    ("channelMixer", "xxx.."),
    ("colorLookup", "xxx.."),
    ("selectiveColor", "x.x.."),
    ("invert", "....x"),
    ("posterize", "....x"),
    ("threshold", "....x"),
    ("gradientMap", "....x"),
];

/// One pixel layer below one layer of each measured kind, named after it, and a group with an Invert and a Hue/Saturation.
fn source() -> Document {
    let mut doc = Document::new("Kinds", Size::new(2, 1), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Pixels", PixelFormat::RGBA8);
    pixels.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.8, 0.3, 0.1, 1.0]);
    doc.layers.push(pixels);
    let mut s = crate::session();
    s.add_document(doc, None);
    for (kind, _) in MEASURED {
        s.execute(&format!("layer.newAdjustmentLayer.{kind}"), json!({})).unwrap();
    }
    let mut doc = (*s.active().unwrap().doc).clone();
    for (layer, (kind, _)) in doc.layers.iter_mut().skip(1).zip(MEASURED) {
        layer.name = kind.into();
    }
    let grouped = |kind: &str| {
        let mut layer = doc.layers.iter().find(|layer| layer.name == kind).unwrap().clone();
        layer.id = LayerId::fresh();
        layer.name = format!("grouped {kind}");
        layer
    };
    let mut group = Layer::group("Group", vec![grouped("invert"), grouped("hueSaturation")]);
    group.visible = false;
    doc.layers.push(group);
    doc
}

fn convert(doc: Document, entry: &str) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    let params = if entry == "image.mode.bits32" { json!({"flatten": false}) } else { json!({}) };
    s.execute(entry, params).unwrap();
    s
}

#[test]
fn each_mode_discards_the_measured_kinds_without_a_trace() {
    let source = source();
    for (column, entry) in ENTRIES.into_iter().enumerate() {
        let discarded = |name: &str| MEASURED.iter().any(|(kind, marks)| *kind == name && marks.as_bytes()[column] == b'x');
        let mut without = source.clone();
        without.layers.retain(|layer| !discarded(&layer.name));
        let expected: Vec<_> = without.layers.iter().map(|layer| layer.id).collect();

        let converted = convert(source.clone(), entry);
        let state = converted.active().unwrap();
        assert_eq!(state.doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), expected, "{entry}");
        assert_eq!(state.history.past_len(), 1, "{entry}");
        // Kinds in a group were not measured and stay.
        assert_eq!(state.doc.layers.last().unwrap().children().unwrap().len(), 2, "{entry}");
        assert_eq!(mode_change_warns_about_adjustments(&source, entry), entry != "image.mode.bits16", "{entry}");
        assert!(!mode_change_warns_about_adjustments(&without, entry), "{entry}");

        let control = convert(without, entry);
        let control = &control.active().unwrap().doc;
        assert_eq!(photocraft_compose::flatten(&state.doc).px, photocraft_compose::flatten(control).px, "{entry}");
    }
}
