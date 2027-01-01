//! Dynamic Text keys of a type layer's `TySh` descriptor (#17426): what opening reads, what
//! saving writes, and that a save keeps them. The expected keys are the ones the reference
//! application was measured to write.

use std::sync::Arc;

use photocraft_doc::TextLayer;
use photocraft_doc::text::{DynamicLayout, DynamicPosition, DynamicText};

use super::{D, Id, UnicodeString, build_tysh, enumv, parse_tysh, restore_dynamic_text, text_layer_from_tysh, write_tysh};

type Keys = Vec<(&'static str, D)>;

fn block(line_gap: f64, word_gap: f64) -> Keys {
    vec![
        ("textDynamicConvert", enumv("textDynamicConvert", "textDynamicToBlockType")),
        ("textDynamicLineGap", D::Double(line_gap)),
        ("textDynamicWordGapV2", D::Double(word_gap)),
        ("textDynamicMagicPath", D::Boolean(true)),
    ]
}

fn on_path(convert: &str, alignment: &str, direction: &str, align_to: &str, end: f64) -> Keys {
    vec![
        ("textDynamicConvert", enumv("textDynamicConvert", convert)),
        ("textDynamicPathAlignment", enumv("textDynamicPathAlignment", alignment)),
        ("textDynamicPathDirection", enumv("textDynamicPathDirection", direction)),
        ("textDynamicPathAlignTo", enumv("textDynamicPathAlignTo", align_to)),
        ("textDynamicPathStartOffset", D::Double(0.0)),
        ("textDynamicPathEndOffset", D::Double(end)),
        ("textDynamicMagicPath", D::Boolean(true)),
    ]
}

const TOP: &str = "textDynamicPathAlignmentHorizontalOrCenter";
const CENTER: &str = "textDynamicPathAlignmentEmboxCenter";
const CAP: &str = "textDynamicPathAlignmentCapHeight";

fn circle(alignment: &str, direction: &str, align_to: &str) -> Keys {
    on_path("textDynamicToCircle", alignment, direction, align_to, 3.94)
}

fn arch() -> Keys {
    on_path("textDynamicToSemiCircleUp", TOP, "Clockwise", "Top", 2.0)
}

fn bow() -> Keys {
    on_path("textDynamicToSemiCircleDown", CAP, "Clockwise", "Bottom", 2.0)
}

fn fit_off() -> Keys {
    vec![("textDynamicMagicPath", D::Boolean(false))]
}

/// A type layer's `TySh` whose text descriptor also holds `keys`.
fn tysh_with(keys: &[(&str, D)]) -> Vec<u8> {
    let plain = build_tysh(&TextLayer { text: "Dynamic type".into(), ..Default::default() }, 72.0, None).expect("a type record");
    let mut t = parse_tysh(&plain).expect("our own record parses");
    t.text.items.extend(keys.iter().map(|(k, v)| (Id::new(k), v.clone())));
    write_tysh(&t).expect("the record is written")
}

/// Opens a `TySh` as PSD import does: the layer keeps the record it was read from.
fn open(tysh: &[u8]) -> TextLayer {
    let mut layer = text_layer_from_tysh(tysh, 72.0).expect("opens as type");
    layer.psd_raw = Some(Arc::new(tysh.to_vec()));
    layer
}

/// Saves `layer` as the type commands do after an edit: its record rebuilt from `psd_raw`.
fn save(layer: &TextLayer) -> Vec<u8> {
    build_tysh(layer, 72.0, None).expect("a type record")
}

/// The `textDynamic*` items of a `TySh`'s text descriptor, in order.
fn dynamic_items(tysh: &[u8]) -> Vec<(Id, D)> {
    let t = parse_tysh(tysh).expect("the record parses");
    t.text.items.into_iter().filter(|(k, _)| k.as_bytes().starts_with(b"textDynamic")).collect()
}

/// Keys and values as text (an enumeration by its value only), to compare what was written with
/// the measured keys.
fn summary(items: &[(Id, D)]) -> Vec<(String, String)> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    items
        .iter()
        .map(|(k, v)| {
            let value = match v {
                D::Enumerated { value, .. } => text(value.as_bytes()),
                D::Double(x) => format!("{x}"),
                D::Boolean(b) => b.to_string(),
                other => format!("{other:?}"),
            };
            (text(k.as_bytes()), value)
        })
        .collect()
}

fn keys_summary(keys: &[(&str, D)]) -> Vec<(String, String)> {
    summary(&keys.iter().map(|(k, v)| (Id::new(k), v.clone())).collect::<Vec<_>>())
}

/// What a layer opened from some keys must say.
#[derive(Debug)]
enum Want {
    /// Block with its word and line spacing (the fractions the file stores).
    Block { word: f32, line: f32 },
    /// Circle, Arch or Bow with its position and direction.
    Path { layout: DynamicLayout, position: DynamicPosition, reverse: bool },
    /// Ordinary type.
    Plain,
}

fn check(name: &str, got: Option<DynamicText>, want: &Want) {
    match (want, got) {
        (Want::Plain, None) => {}
        (Want::Block { word, line }, Some(d)) => {
            assert_eq!(d.layout, DynamicLayout::Block, "{name}");
            assert_eq!((d.word_spacing, d.line_spacing), (*word, *line), "{name}: word and line spacing");
        }
        (Want::Path { layout, position, reverse }, Some(d)) => {
            assert_eq!((d.layout, d.position, d.reverse), (*layout, *position, *reverse), "{name}");
        }
        _ => panic!("{name}: opened as {got:?}, want {want:?}"),
    }
}

fn path(layout: DynamicLayout, position: DynamicPosition, reverse: bool) -> Want {
    Want::Path { layout, position, reverse }
}

/// Every measured key set with the layout it stands for.
fn measured() -> Vec<(&'static str, Keys, Want)> {
    use DynamicLayout::{Arch, Bow, Circle};
    use DynamicPosition::{Above, Below, Centered};
    vec![
        ("block", block(0.25, 1.0), Want::Block { word: 1.0, line: 0.25 }),
        ("block, word spacing 37 %", block(0.25, 0.37), Want::Block { word: 0.37, line: 0.25 }),
        ("circle", circle(TOP, "Clockwise", "Top"), path(Circle, Above, false)),
        ("circle, centered", circle(CENTER, "Clockwise", "Center"), path(Circle, Centered, false)),
        ("circle, below", circle(CAP, "Clockwise", "Bottom"), path(Circle, Below, false)),
        ("circle, reversed", circle(TOP, "CounterClockwise", "Top"), path(Circle, Above, true)),
        ("arch", arch(), path(Arch, Above, false)),
        ("arch, centered and reversed", on_path("textDynamicToSemiCircleUp", CENTER, "CounterClockwise", "Center", 2.0), path(Arch, Centered, true)),
        ("bow", bow(), path(Bow, Below, false)),
        ("bow, centered", on_path("textDynamicToSemiCircleDown", CENTER, "Clockwise", "Center", 2.0), path(Bow, Centered, false)),
        ("fit off", fit_off(), Want::Plain),
        ("no keys", Vec::new(), Want::Plain),
    ]
}

#[test]
fn opening_reads_the_layout_its_keys_store() {
    for (name, keys, want) in measured() {
        check(name, open(&tysh_with(&keys)).dynamic, &want);
    }
}

#[test]
fn saving_writes_the_keys_the_reference_application_writes() {
    use DynamicLayout::{Arch, Block, Bow, Circle};
    use DynamicPosition::{Above, Below, Centered};
    let on = |layout, position, reverse| DynamicText { position, reverse, ..DynamicText::new(layout) };
    let cases: Vec<(&str, DynamicText, Keys)> = vec![
        ("block", DynamicText { word_spacing: 1.0, line_spacing: 0.25, ..DynamicText::new(Block) }, block(0.25, 1.0)),
        ("block, word spacing 37 %", DynamicText { word_spacing: 0.37, line_spacing: 0.25, ..DynamicText::new(Block) }, block(0.25, 0.37)),
        ("circle", on(Circle, Above, false), circle(TOP, "Clockwise", "Top")),
        ("circle, centered", on(Circle, Centered, false), circle(CENTER, "Clockwise", "Center")),
        ("circle, below", on(Circle, Below, false), circle(CAP, "Clockwise", "Bottom")),
        ("circle, reversed", on(Circle, Above, true), circle(TOP, "CounterClockwise", "Top")),
        ("arch", on(Arch, Above, false), arch()),
        ("bow", on(Bow, Below, false), bow()),
    ];
    for (name, dynamic, keys) in cases {
        // A new layer (no record yet) and one opened from a PSD of ordinary type.
        let new = TextLayer { text: "Dynamic type".into(), dynamic: Some(dynamic), ..Default::default() };
        assert_eq!(summary(&dynamic_items(&save(&new))), keys_summary(&keys), "{name}: new layer");
        let mut opened = open(&tysh_with(&[]));
        opened.dynamic = Some(dynamic);
        assert_eq!(summary(&dynamic_items(&save(&opened))), keys_summary(&keys), "{name}: opened layer");
    }
}

#[test]
fn turning_dynamic_text_off_keeps_only_magic_path_false() {
    for (name, keys, want) in measured() {
        if matches!(want, Want::Plain) {
            continue;
        }
        let mut layer = open(&tysh_with(&keys));
        layer.dynamic = None;
        assert_eq!(summary(&dynamic_items(&save(&layer))), keys_summary(&fit_off()), "{name}");
    }
}

#[test]
fn changing_the_layout_rewrites_the_keys() {
    // Circle to Block drops the path keys; Block to Bow drops the spacings.
    let mut layer = open(&tysh_with(&circle(TOP, "Clockwise", "Top")));
    layer.dynamic = Some(DynamicText { word_spacing: 0.37, line_spacing: 0.25, ..DynamicText::new(DynamicLayout::Block) });
    let saved = save(&layer);
    assert_eq!(summary(&dynamic_items(&saved)), keys_summary(&block(0.25, 0.37)));
    let mut layer = open(&saved);
    layer.dynamic = Some(DynamicText::new(DynamicLayout::Bow));
    assert_eq!(summary(&dynamic_items(&save(&layer))), keys_summary(&bow()));
}

#[test]
fn a_save_keeps_every_dynamic_key_and_value() {
    // Offsets nobody has measured the meaning of survive as read.
    let mut odd_offsets = circle(CENTER, "CounterClockwise", "Center");
    odd_offsets[4].1 = D::Double(0.5);
    odd_offsets[5].1 = D::Double(3.0);
    let cases = [
        ("block", block(0.25, 0.37)),
        ("negative line gap", block(-0.5, 1.0)),
        ("circle", odd_offsets),
        ("arch", arch()),
        ("bow", bow()),
        ("fit off", fit_off()),
    ];
    for (name, keys) in cases {
        let tysh = tysh_with(&keys);
        let opened = open(&tysh);
        let saved = save(&opened);
        assert_eq!(dynamic_items(&saved), dynamic_items(&tysh), "{name}: saved");
        let reopened = open(&saved);
        assert_eq!(reopened.dynamic, opened.dynamic, "{name}: reopened");
        assert_eq!(dynamic_items(&save(&reopened)), dynamic_items(&tysh), "{name}: saved again");
    }
}

#[test]
fn a_new_direction_keeps_the_file_offsets_of_the_same_layout() {
    let mut keys = circle(TOP, "Clockwise", "Top");
    keys[4].1 = D::Double(0.5);
    keys[5].1 = D::Double(3.0);
    let mut layer = open(&tysh_with(&keys));
    let mut reversed = layer.dynamic.expect("opens as Circle");
    reversed.reverse = true;
    layer.dynamic = Some(reversed);
    let mut want = keys.clone();
    want[2].1 = enumv("textDynamicPathDirection", "CounterClockwise");
    assert_eq!(summary(&dynamic_items(&save(&layer))), keys_summary(&want));
}

/// #27278: the range is 0 to 200 %, and a new conversion has 25 %.
#[test]
fn a_line_gap_below_zero_opens_as_zero_and_a_missing_one_as_the_default() {
    let gap = |keys: &Keys| open(&tysh_with(keys)).dynamic.map(|d| d.line_spacing);
    assert_eq!(gap(&block(-0.5, 1.0)), Some(0.0));
    let missing: Keys = block(0.5, 1.0).into_iter().filter(|(k, _)| *k != "textDynamicLineGap").collect();
    assert_eq!(gap(&missing), Some(0.25));
}

/// A word-spacing edit keeps the line gap below zero that the file stores; a line-spacing edit replaces it.
#[test]
fn a_word_spacing_edit_keeps_a_stored_line_gap_below_zero() {
    let mut layer = open(&tysh_with(&block(-0.25, 1.0)));
    let mut next = layer.dynamic.expect("opens as Block");
    next.word_spacing = 1.5;
    layer.dynamic = Some(next);
    assert_eq!(summary(&dynamic_items(&save(&layer))), keys_summary(&block(-0.25, 1.5)));
    next.line_spacing = 0.5;
    layer.dynamic = Some(next);
    assert_eq!(summary(&dynamic_items(&save(&layer))), keys_summary(&block(0.5, 1.5)));
}

#[test]
fn malformed_keys_open_as_plain_type_and_are_kept() {
    let with = |mut keys: Keys, at: usize, value: D| {
        keys[at].1 = value;
        keys
    };
    let text = |s: &str| D::Text(UnicodeString::new(s));
    let circle_top = || circle(TOP, "Clockwise", "Top");
    let cases: Vec<(&str, Keys)> = vec![
        ("layout as text", with(block(0.25, 1.0), 0, text("textDynamicToBlockType"))),
        ("unknown layout", with(block(0.25, 1.0), 0, enumv("textDynamicConvert", "textDynamicToSpiral"))),
        ("line gap as text", with(block(0.25, 1.0), 1, text("0.25"))),
        ("line gap out of range", with(block(0.25, 1.0), 1, D::Double(50.0))),
        ("word gap out of range", with(block(0.25, 1.0), 2, D::Double(-1.0))),
        ("magic path as a number", with(block(0.25, 1.0), 3, D::Integer(1))),
        ("unknown alignment", with(circle_top(), 1, enumv("textDynamicPathAlignment", "textDynamicPathAlignmentSideways"))),
        ("alignment and align-to disagree", with(circle_top(), 3, enumv("textDynamicPathAlignTo", "Bottom"))),
        ("unknown direction", with(circle_top(), 2, enumv("textDynamicPathDirection", "Sideways"))),
        ("align-to as a number", with(circle_top(), 3, D::Integer(3))),
        ("offset as text", with(circle_top(), 5, text("3.94"))),
        ("alignment without align-to", circle_top().into_iter().filter(|(k, _)| *k != "textDynamicPathAlignTo").collect()),
    ];
    for (name, keys) in cases {
        let tysh = tysh_with(&keys);
        let layer = open(&tysh);
        assert_eq!(layer.dynamic, None, "{name}: opens as ordinary type");
        assert_eq!(dynamic_items(&save(&layer)), dynamic_items(&tysh), "{name}: keys kept");
    }
}

#[test]
fn a_layer_loaded_without_its_layout_gets_it_back_before_its_record_is_rebuilt() {
    // A `.pcraft` from before the layout was stored: the record has the keys, the layer has none.
    let mut layer = open(&arch_record());
    let want = layer.dynamic;
    assert!(want.is_some());
    layer.dynamic = None;
    restore_dynamic_text(&mut layer);
    assert_eq!(layer.dynamic, want);
    assert_eq!(dynamic_items(&save(&layer)), dynamic_items(&arch_record()));
    // Ordinary type stays ordinary.
    let mut plain = open(&tysh_with(&[]));
    restore_dynamic_text(&mut plain);
    assert_eq!(plain.dynamic, None);
}

fn arch_record() -> Vec<u8> {
    tysh_with(&arch())
}
