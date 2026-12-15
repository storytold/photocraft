//! Dynamic Text keys in the PSD type descriptor (#17426): open reads the layout, save writes the
//! reference application's keys, and keys PhotoCraft can't read are kept as they are. Expected key
//! sets are the reference application's, as measured (`plan/specs/dynamic-text.md` §4.1).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{D, Descriptor, DynamicText, DynamicTextPosition, Id, TextLayer, TySh, build_tysh, parse_tysh, text_layer_from_tysh, write_tysh};

const CONVERT: &str = "textDynamicConvert";
const MAGIC: &str = "textDynamicMagicPath";
const ALIGNMENT: &str = "textDynamicPathAlignment";

fn enumerated(key: &str, value: &str) -> D {
    D::Enumerated { type_id: Id::new(key), value: Id::new(value) }
}

/// The reference application's keys for a layout (with the start and end offsets given).
fn reference(convert: &str, alignment: &str, direction: &str, align_to: &str, start: f64, end: f64) -> Vec<(&'static str, D)> {
    vec![
        (CONVERT, enumerated(CONVERT, convert)),
        (ALIGNMENT, enumerated(ALIGNMENT, &format!("{ALIGNMENT}{alignment}"))),
        ("textDynamicPathDirection", enumerated("textDynamicPathDirection", direction)),
        ("textDynamicPathAlignTo", enumerated("textDynamicPathAlignTo", align_to)),
        ("textDynamicPathStartOffset", D::Double(start)),
        ("textDynamicPathEndOffset", D::Double(end)),
        (MAGIC, D::Boolean(true)),
    ]
}

fn block(word: f64, line: f64) -> Vec<(&'static str, D)> {
    vec![
        (CONVERT, enumerated(CONVERT, "textDynamicToBlockType")),
        ("textDynamicLineGap", D::Double(line)),
        ("textDynamicWordGapV2", D::Double(word)),
        (MAGIC, D::Boolean(true)),
    ]
}

fn off() -> Vec<(&'static str, D)> {
    vec![(MAGIC, D::Boolean(false))]
}

/// A plain 24 pt type layer's `TySh` with `keys` added to its text descriptor.
fn tysh_with(keys: &[(&str, D)]) -> Vec<u8> {
    let plain = TextLayer { text: "Hello".into(), size_pt: 24.0, ..Default::default() };
    let mut t: TySh = parse_tysh(&build_tysh(&plain, 72.0, None).unwrap()).unwrap();
    for (k, v) in keys {
        t.text.items.push((Id::new(k), v.clone()));
    }
    write_tysh(&t).unwrap()
}

/// Opens `tysh` as the PSD reader does: the model, with the block kept as `psd_raw`.
fn open(tysh: &[u8]) -> TextLayer {
    let mut layer = text_layer_from_tysh(tysh, 72.0).expect("a type layer");
    layer.psd_raw = Some(Arc::new(tysh.to_vec()));
    layer
}

/// The `textDynamic*` items of a `TySh`, in stored order.
fn dynamic_items(tysh: &[u8]) -> Vec<(Id, D)> {
    let t: Descriptor = parse_tysh(tysh).unwrap().text;
    t.items.into_iter().filter(|(k, _)| k.as_bytes().starts_with(b"textDynamic")).collect()
}

/// The `textDynamic*` keys of a `TySh` by name, order aside.
fn dynamic_keys(tysh: &[u8]) -> BTreeMap<String, D> {
    dynamic_items(tysh).into_iter().map(|(k, v)| (String::from_utf8_lossy(k.as_bytes()).into_owned(), v)).collect()
}

fn named(keys: Vec<(&str, D)>) -> BTreeMap<String, D> {
    keys.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn circle(position: DynamicTextPosition, reverse: bool) -> DynamicText {
    DynamicText::Circle { position, reverse }
}

/// Every layout, Position and Reverse with the keys the reference application stores for it.
fn measured() -> Vec<(DynamicText, Vec<(&'static str, D)>)> {
    use DynamicTextPosition::{Above, Below, Centered};
    vec![
        (DynamicText::Block { word_gap: 1.0, line_gap: 0.25 }, block(1.0, 0.25)),
        (DynamicText::Block { word_gap: 0.37, line_gap: 0.25 }, block(0.37, 0.25)),
        (circle(Above, false), reference("textDynamicToCircle", "HorizontalOrCenter", "Clockwise", "Top", 0.0, 3.94)),
        (circle(Centered, false), reference("textDynamicToCircle", "EmboxCenter", "Clockwise", "Center", 0.0, 3.94)),
        (circle(Below, false), reference("textDynamicToCircle", "CapHeight", "Clockwise", "Bottom", 0.0, 3.94)),
        (circle(Above, true), reference("textDynamicToCircle", "HorizontalOrCenter", "CounterClockwise", "Top", 0.0, 3.94)),
        (DynamicText::Arch { position: Above, reverse: false }, reference("textDynamicToSemiCircleUp", "HorizontalOrCenter", "Clockwise", "Top", 0.0, 2.0)),
        (DynamicText::Bow { position: Below, reverse: false }, reference("textDynamicToSemiCircleDown", "CapHeight", "Clockwise", "Bottom", 0.0, 2.0)),
        (
            DynamicText::Bow { position: Centered, reverse: true },
            reference("textDynamicToSemiCircleDown", "EmboxCenter", "CounterClockwise", "Center", 0.0, 2.0),
        ),
        (DynamicText::Off, off()),
    ]
}

#[test]
fn opening_reads_each_layout_with_its_spacing_position_and_reverse() {
    for (expected, keys) in measured() {
        let layer = open(&tysh_with(&keys));
        assert_eq!(layer.dynamic, Some(expected), "{keys:?}");
        // The conversion leaves the character data alone.
        assert_eq!((layer.text.as_str(), layer.size_pt), ("Hello", 24.0), "{expected:?}");
    }
    // A plain type layer is not dynamic.
    assert_eq!(open(&tysh_with(&[])).dynamic, None);
}

#[test]
fn saving_a_new_dynamic_layer_writes_the_reference_keys() {
    for (dynamic, keys) in measured() {
        let layer = TextLayer { text: "Hello".into(), dynamic: Some(dynamic), ..Default::default() };
        assert_eq!(dynamic_keys(&build_tysh(&layer, 72.0, None).unwrap()), named(keys), "{dynamic:?}");
    }
    // A plain layer gets none.
    let plain = TextLayer { text: "Hello".into(), ..Default::default() };
    assert!(dynamic_keys(&build_tysh(&plain, 72.0, None).unwrap()).is_empty());
}

/// Open, edit the text (so the record is rebuilt), save, reopen: the keys come back unchanged,
/// also offsets PhotoCraft has no control for.
#[test]
fn an_edited_layer_keeps_every_dynamic_key_through_save_and_reopen() {
    let mut cases = measured();
    // Offsets the reference application wrote after its path markers moved.
    cases.push((circle(DynamicTextPosition::Above, false), reference("textDynamicToCircle", "HorizontalOrCenter", "Clockwise", "Top", 1.5, 7.25)));
    for (expected, keys) in cases {
        let file = tysh_with(&keys);
        let mut layer = open(&file);
        layer.text = "Hello there".into();
        let saved = build_tysh(&layer, 72.0, None).unwrap();
        assert_eq!(dynamic_items(&saved), dynamic_items(&file), "{expected:?}");
        let reopened = open(&saved);
        assert_eq!((reopened.dynamic, reopened.text.as_str()), (Some(expected), "Hello there"));
    }
}

#[test]
fn changing_the_layout_rewrites_the_keys() {
    let moved = tysh_with(&reference("textDynamicToCircle", "HorizontalOrCenter", "Clockwise", "Top", 1.5, 7.25));
    let mut layer = open(&moved);
    // Reverse on the same circle: the file's offsets stay.
    layer.dynamic = Some(circle(DynamicTextPosition::Above, true));
    let saved = build_tysh(&layer, 72.0, None).unwrap();
    assert_eq!(dynamic_keys(&saved), named(reference("textDynamicToCircle", "HorizontalOrCenter", "CounterClockwise", "Top", 1.5, 7.25)));
    // Another layout: its own defaults.
    layer.dynamic = Some(DynamicText::Bow { position: DynamicTextPosition::Below, reverse: false });
    let saved = build_tysh(&layer, 72.0, None).unwrap();
    assert_eq!(dynamic_keys(&saved), named(reference("textDynamicToSemiCircleDown", "CapHeight", "Clockwise", "Bottom", 0.0, 2.0)));
    // Fit off: only the magic-path flag, false.
    layer.dynamic = Some(DynamicText::Off);
    assert_eq!(dynamic_keys(&build_tysh(&layer, 72.0, None).unwrap()), named(off()));
    // Block spacing changed.
    let mut layer = open(&tysh_with(&block(1.0, 0.25)));
    layer.dynamic = Some(DynamicText::Block { word_gap: 0.37, line_gap: 1.5 });
    assert_eq!(dynamic_keys(&build_tysh(&layer, 72.0, None).unwrap()), named(block(0.37, 1.5)));
}

#[test]
fn unreadable_dynamic_keys_open_as_plain_text_and_are_kept() {
    let circle_keys = || reference("textDynamicToCircle", "HorizontalOrCenter", "Clockwise", "Top", 0.0, 3.94);
    let replace = |mut keys: Vec<(&'static str, D)>, key: &str, value: D| {
        let slot = keys.iter_mut().find(|(k, _)| *k == key).expect("the key");
        slot.1 = value;
        keys
    };
    let malformed: Vec<Vec<(&str, D)>> = vec![
        // Wrong types.
        replace(block(1.0, 0.25), CONVERT, D::Text(super::UnicodeString::new_nul("textDynamicToBlockType"))),
        replace(block(1.0, 0.25), "textDynamicWordGapV2", D::Boolean(true)),
        replace(block(1.0, 0.25), MAGIC, D::Integer(1)),
        replace(circle_keys(), "textDynamicPathEndOffset", enumerated("x", "y")),
        // Out of range or not a number.
        block(3.5, 0.25),
        block(1.0, -0.25),
        block(f64::NAN, 0.25),
        block(1.0, f64::INFINITY),
        // Unknown names.
        replace(block(1.0, 0.25), CONVERT, enumerated(CONVERT, "textDynamicToSpiral")),
        replace(circle_keys(), ALIGNMENT, enumerated(ALIGNMENT, "textDynamicPathAlignmentSideways")),
        replace(circle_keys(), "textDynamicPathDirection", enumerated("textDynamicPathDirection", "Sideways")),
        // An alignment with the wrong edge.
        replace(circle_keys(), "textDynamicPathAlignTo", enumerated("textDynamicPathAlignTo", "Bottom")),
        // Missing pieces, contradictions.
        block(1.0, 0.25).into_iter().filter(|(k, _)| *k != "textDynamicLineGap").collect(),
        circle_keys().into_iter().filter(|(k, _)| *k != ALIGNMENT).collect(),
        replace(block(1.0, 0.25), MAGIC, D::Boolean(false)),
        vec![(MAGIC, D::Boolean(true))],
        vec![("textDynamicSomethingNew", D::Double(1.0))],
    ];
    for keys in malformed {
        let file = tysh_with(&keys);
        let mut layer = open(&file);
        assert_eq!((layer.dynamic, layer.text.as_str()), (None, "Hello"), "{keys:?}");
        layer.text = "Hello there".into();
        // Compared as written out: a NaN is not equal to itself.
        let saved = build_tysh(&layer, 72.0, None).unwrap();
        assert_eq!(format!("{:?}", dynamic_items(&saved)), format!("{:?}", dynamic_items(&file)), "{keys:?}");
    }
}
