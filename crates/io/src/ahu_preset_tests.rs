//! `.ahu` Hue/Saturation preset files (#14756): the 100-byte layout of the PSD file format
//! specification's Hue/Saturation block, a round trip through the writer and the reader, a file
//! built from that layout by hand, and bytes that are not a preset file.

use photocraft_doc::Adjustment;
use photocraft_doc::adjust::HueRange;

use super::{LEN, read, write};

/// Big-endian 16-bit words, as the layout stores every value.
fn words(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A file laid out by hand from the specification: version 2, the Colorize flag and a padding
/// byte, the Colorize triplet, the master triplet, then six ranges of four range values and a
/// triplet each.
fn reference_file(colorize: bool, colorized: [i16; 3], master: [i16; 3], ranges: [[i16; 7]; 6]) -> Vec<u8> {
    let mut bytes = words(&[2]);
    bytes.extend([u8::from(colorize), 0]);
    bytes.extend(words(&colorized));
    bytes.extend(words(&master));
    for range in ranges {
        bytes.extend(words(&range));
    }
    bytes
}

/// Six ranges that differ from each other and from the defaults, so a range read into the wrong
/// slot shows up.
fn shifted_ranges() -> [[i16; 7]; 6] {
    std::array::from_fn(|i| {
        let at = i as i16 * 60;
        [(at + 345) % 360, (at + 355) % 360, (at + 5) % 360, (at + 15) % 360, 10 + i as i16, -20 - i as i16, 5 * i as i16]
    })
}

/// An adjustment with every value away from its default: both sets, every range.
fn edited(colorize: bool) -> Adjustment {
    let ranges = std::array::from_fn(|i| {
        let start = i as f32 * 60.0;
        HueRange {
            hue: 12.0 + i as f32,
            saturation: -30.0 + i as f32,
            lightness: 7.0 * i as f32,
            bounds: HueRange::canonical_bounds([start - 40.0, start - 10.0, start + 10.0, start + 40.0]),
        }
    });
    let (active, inactive) = if colorize { ([200.0, 60.0, -15.0], [-35.0, 40.0, 10.0]) } else { ([-35.0, 40.0, 10.0], [200.0, 60.0, -15.0]) };
    Adjustment::HueSaturation { hue: active[0], saturation: active[1], lightness: active[2], colorize, ranges, inactive: Some(inactive) }
}

#[test]
fn a_saved_preset_is_100_bytes_and_reads_back_unchanged() {
    for colorize in [false, true] {
        let adj = edited(colorize);
        let bytes = write(&adj).expect("a Hue/Saturation adjustment writes");
        assert_eq!(bytes.len(), LEN, "the file has the layout's length");
        assert_eq!(read(&bytes).expect("the written file reads"), adj, "every value comes back, ranges and the hidden set included (colorize {colorize})");
    }
}

#[test]
fn the_colorize_slots_hold_the_colorize_values_with_colorize_off() {
    let bytes = write(&edited(false)).expect("a Hue/Saturation adjustment writes");
    let colorize_slots: Vec<i16> = bytes[4..10].chunks(2).map(|w| i16::from_be_bytes([w[0], w[1]])).collect();
    // The Colorize hue 200 is stored signed, as -160.
    assert_eq!(colorize_slots, [-160, 60, -15], "the Colorize slots keep the Colorize values, not defaults");
    assert_eq!(bytes[2], 0, "and the Colorize flag is off");
}

#[test]
fn a_file_laid_out_by_the_specification_loads_with_its_values() {
    let ranges = shifted_ranges();
    let file = reference_file(false, [-160, 60, -15], [-35, 40, 10], ranges);
    assert_eq!(file.len(), LEN);
    let Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges: read_ranges, inactive } = read(&file).expect("the file reads") else {
        panic!("a Hue/Saturation adjustment");
    };
    assert!(!colorize);
    assert_eq!([hue, saturation, lightness], [-35.0, 40.0, 10.0], "the master values are the active set");
    assert_eq!(inactive, Some([200.0, 60.0, -15.0]), "the Colorize values are kept, the hue read as 0..360");
    for (i, (got, raw)) in read_ranges.iter().zip(ranges).enumerate() {
        assert_eq!([got.hue, got.saturation, got.lightness], [raw[4], raw[5], raw[6]].map(f32::from), "range {i}'s values");
        let expected = HueRange::canonical_bounds([raw[0], raw[1], raw[2], raw[3]].map(f32::from));
        assert_eq!(got.bounds, expected, "range {i}'s four range values");
    }

    let tinted = reference_file(true, [120, 50, -20], [0, 0, 0], ranges);
    let Adjustment::HueSaturation { hue, saturation, lightness, colorize, inactive, .. } = read(&tinted).expect("the file reads") else {
        panic!("a Hue/Saturation adjustment");
    };
    assert!(colorize);
    assert_eq!([hue, saturation, lightness], [120.0, 50.0, -20.0], "with Colorize on the Colorize values are the active set");
    assert_eq!(inactive, None, "master values at their defaults are no hidden set");
}

#[test]
fn bytes_that_are_not_a_preset_file_are_errors() {
    let good = reference_file(false, [30, 25, 0], [10, 20, 30], shifted_ranges());
    assert!(read(&good).is_ok(), "the unaltered file reads");
    let altered = |at: usize, value: i16| {
        let mut bytes = good.clone();
        bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
        bytes
    };
    let mut flagged = good.clone();
    flagged[2] = 7;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("short", good[..LEN - 1].to_vec()),
        ("long", [good.as_slice(), &[0]].concat()),
        ("version 1", altered(0, 1)),
        ("Colorize flag 7", flagged),
        ("master saturation 300", altered(12, 300)),
        ("master hue -500", altered(10, -500)),
        ("Colorize saturation -10", altered(6, -10)),
        ("Colorize lightness 101", altered(8, 101)),
        ("a range's lightness -32768", altered(16 + 14 * 5 + 12, i16::MIN)),
        ("all 0xFF", vec![0xFF; LEN]),
    ];
    for (what, bytes) in cases {
        assert!(read(&bytes).is_err(), "{what}: refused");
    }
}
