//! Raw Options' Guess button (#29364): it works out a blank size, or the header the size leaves over, from the file
//! size and the fields as they stand, keeps the dialog open, raises no alert when nothing fits, takes the access key
//! G, and OK opens the file with the values the fields show.
//!
//! The UI tests press Guess with its access key where the case only checks that nothing changes, so the same test
//! runs on a tree without the button too.

use super::tests::{H, NOTES, dialog, fields, gray_bytes, harness, notes_file, open_as_raw, set};
use super::*;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_io::photoshop_raw::{MAX_CHANNELS, RawGuess, guess};

/// Raw Options open on a file of `bytes`.
fn asked(case: &str, bytes: &[u8]) -> H {
    let path = notes_file(&format!("guess-{case}"), bytes);
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    h
}

/// Writes `value` into the field `key` as the dialog's own code does, unchecked: a blank side (0, as a blank
/// Width or Height is today, #29362) or a Count or Depth whose row is greyed (#29358, #29361).
fn put(h: &mut H, key: &str, value: FieldValue) {
    let id = dialog(h).expect("Raw Options is open");
    h.state_mut().framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).expect("Raw Options is a form").set_field(key, value);
    h.run_steps(3);
}

/// Width, Height and Header Size as the fields hold them.
fn sizes(h: &H) -> [Value; 3] {
    let f = fields(h);
    [f["width"].clone(), f["height"].clone(), f["header"].clone()]
}

/// Presses the Guess button with the pointer.
fn press(h: &mut H) {
    h.get_by_label("Guess").click();
    h.run_steps(3);
}

/// Presses the access key G: Alt+G on Windows and Linux; on macOS, where Option types a character, the plain letter
/// while a button, not a text field, holds the focus (as for Swap and the other footer buttons).
fn access_key(h: &mut H) {
    let modifiers = if cfg!(target_os = "macos") {
        h.get_by_label("Cancel").focus();
        h.run_steps(2);
        Modifiers::NONE
    } else {
        Modifiers::ALT
    };
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::G, physical_key: Some(Key::G), pressed, repeat: false, modifiers });
    }
    h.run_steps(3);
}

/// Every open dialog is Raw Options: it stayed open and no alert came up.
fn only_raw_options(h: &H) -> bool {
    let open = h.state().framework.dialogs.open_dialogs();
    open.len() == 1 && open.iter().all(|d| d.key.as_deref() == Some(KIND))
}

/// Whether Retain When Saving is greyed out.
fn retain_greyed(h: &H) -> bool {
    h.get_by_label("Retain When Saving").accesskit_node().is_disabled()
}

/// A layout with the fields of one table row: Header Size 0, one byte order and Interleaved as they don't count.
fn row(width: u32, height: u32, channels: u32, depth: u32) -> RawLayout {
    RawLayout { width, height, channels, depth, byte_order: ByteOrder::Mac, interleaved: true, header: 0 }
}

/// Every row of the measured table, as the calculation works it out (the Count 3 and 16 Bits rows can't be set in
/// the dialog until #29358 and #29361 land; the dialog tests below set them past the greyed rows).
#[test]
fn the_calculation_gives_every_measured_row() {
    let cases = [
        (16, row(0, 0, 1, 8), Some(RawGuess::Size(4, 4))),
        (16, row(0, 0, 1, 16), Some(RawGuess::Size(4, 2))),
        (17, row(0, 0, 1, 8), None),
        (16, row(2, 0, 1, 8), Some(RawGuess::Height(8))),
        (16, row(8, 0, 1, 16), Some(RawGuess::Height(1))),
        (16, row(2, 4, 1, 8), Some(RawGuess::Header(8))),
        (16, row(4, 4, 3, 8), None),
        (16, row(8, 2, 1, 16), None),
    ];
    for (len, layout, want) in cases {
        assert_eq!(guess(len, &layout), want, "{len} bytes, {layout:?}");
    }
}

/// Not measured: these keep the values as they are (no Guess existed before, so nothing changed).
#[test]
fn the_calculation_changes_nothing_in_the_cases_not_measured() {
    let with_header = RawLayout { header: 4, ..row(0, 0, 1, 8) };
    assert_eq!(guess(16, &with_header), None, "Header Size above 0, both sides blank");
    assert_eq!(guess(16, &RawLayout { header: 4, ..row(2, 0, 1, 8) }), None, "Header Size above 0, Height blank");
    assert_eq!(guess(16, &RawLayout { header: 4, ..row(2, 4, 1, 8) }), None, "Header Size above 0, both sides set");
    assert_eq!(guess(16, &row(0, 2, 1, 8)), None, "Width blank, Height set");
    assert_eq!(guess(16, &row(3, 0, 1, 8)), None, "Height blank, the bytes don't make whole rows");
    assert_eq!(guess(16, &row(32, 0, 1, 8)), None, "Height blank, a row longer than the file");
    assert_eq!(guess(17, &row(0, 0, 2, 8)), None, "both blank, the bytes don't make whole pixels");
    assert_eq!(guess(16, &row(4, 4, 1, 8)), None, "an exact fit leaves no header to fill in");
}

/// The size picked for both sides blank: a square first, else the nearest factors when the width is at most twice
/// the height (the limit this change picks: 4 × 2 was measured; 17 × 1 is not proposed).
#[test]
fn both_blank_takes_the_nearest_factors_up_to_twice_as_wide_as_tall() {
    let size = |len| guess(len, &row(0, 0, 1, 8));
    assert_eq!(size(8), Some(RawGuess::Size(4, 2)));
    assert_eq!(size(12), Some(RawGuess::Size(4, 3)));
    assert_eq!(size(60_000), Some(RawGuess::Size(250, 240)));
    assert_eq!(size(18), Some(RawGuess::Size(6, 3)), "exactly twice as wide");
    assert_eq!(size(10), None, "5 × 2 is more than twice as wide");
    assert_eq!(size(164), None, "41 × 4");
    assert_eq!(size(17), None, "17 × 1");
    assert_eq!(size(0), None, "an empty file");
}

/// Hostile values give an answer or none, quickly, never a panic or a side past the pixel limit.
#[test]
fn the_calculation_survives_extreme_values() {
    let max = u64::from(MAX_SIDE);
    assert_eq!(guess(max * max, &row(0, 0, 1, 8)), Some(RawGuess::Size(MAX_SIDE, MAX_SIDE)));
    assert_eq!(guess(max * max - 1, &row(0, 0, 1, 8)), None, "299999 × 300001 has a side past the limit");
    assert_eq!(guess(max * max + 1, &row(0, 0, 1, 8)), None);
    assert_eq!(guess(1_000_000_007, &row(0, 0, 1, 8)), None, "a large prime");
    assert_eq!(guess(u64::MAX, &row(0, 0, 1, 8)), None);
    assert_eq!(guess(u64::MAX, &row(MAX_SIDE, 0, 56, 32)), None);
    assert_eq!(guess(u64::MAX, &row(MAX_SIDE, MAX_SIDE, 56, 32)), Some(RawGuess::Header(u64::MAX - max * max * 56 * 4)));
    assert_eq!(guess(16, &row(MAX_SIDE + 1, 0, 1, 8)), None, "a side past the limit");
    assert_eq!(guess(16, &row(2, u32::MAX, 1, 8)), None);
    assert_eq!(guess(16, &row(0, 0, 0, 8)), None, "no channels");
    assert_eq!(guess(16, &row(0, 0, MAX_CHANNELS + 1, 8)), None);
    assert_eq!(guess(16, &row(0, 0, 1, 0)), None, "no depth");
    assert_eq!(guess(16, &row(0, 0, 1, 7)), None);
    assert_eq!(guess(u64::MAX, &RawLayout { header: u64::MAX, ..row(1, 1, 1, 8) }), None);
    assert_eq!(guess(0, &row(1, 1, 1, 8)), None);
}

#[test]
fn guess_fills_in_both_blank_sides_and_keeps_the_dialog_open() {
    let mut h = asked("both-blank", NOTES);
    put(&mut h, "width", FieldValue::Int(0));
    put(&mut h, "height", FieldValue::Int(0));
    press(&mut h);
    assert_eq!(sizes(&h), [json!(4), json!(4), json!(0)]);
    assert!(only_raw_options(&h), "the dialog stays open and shows no alert");
}

#[test]
fn guess_at_16_bits_fills_in_4_by_2() {
    let mut h = asked("both-blank-16", NOTES);
    put(&mut h, "width", FieldValue::Int(0));
    put(&mut h, "height", FieldValue::Int(0));
    put(&mut h, "depth", FieldValue::Text("16".into()));
    press(&mut h);
    assert_eq!(sizes(&h), [json!(4), json!(2), json!(0)]);
    assert!(only_raw_options(&h));
}

/// 17 bytes make no size: the fields stay blank (0 today), with no alert.
#[test]
fn a_17_byte_file_keeps_its_blank_size() {
    let mut h = asked("seventeen", b"hello world 12345");
    let before = sizes(&h);
    assert_eq!(before, [json!(0), json!(0), json!(0)], "nothing is proposed when the dialog opens");
    press(&mut h);
    assert_eq!(sizes(&h), before);
    assert!(only_raw_options(&h), "no alert");
}

#[test]
fn guess_fills_in_the_height_for_the_width() {
    let mut h = asked("height", NOTES);
    set(&mut h, "width", json!(2));
    put(&mut h, "height", FieldValue::Int(0));
    press(&mut h);
    assert_eq!(sizes(&h), [json!(2), json!(8), json!(0)]);
    assert!(only_raw_options(&h));
}

#[test]
fn guess_at_16_bits_fills_in_one_row_for_width_8() {
    let mut h = asked("height-16", NOTES);
    set(&mut h, "width", json!(8));
    put(&mut h, "height", FieldValue::Int(0));
    put(&mut h, "depth", FieldValue::Text("16".into()));
    press(&mut h);
    assert_eq!(sizes(&h), [json!(8), json!(1), json!(0)]);
    assert!(only_raw_options(&h));
}

#[test]
fn guess_puts_the_bytes_left_over_into_the_header_and_frees_retain_when_saving() {
    let mut h = asked("header", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(4));
    assert!(retain_greyed(&h), "greyed before Guess");
    press(&mut h);
    assert_eq!(sizes(&h), [json!(2), json!(4), json!(8)]);
    assert!(!retain_greyed(&h), "Retain When Saving becomes available");
    assert!(only_raw_options(&h));
    set(&mut h, "header", json!(0));
    assert!(retain_greyed(&h), "greyed again once the header is 0");
}

/// Typing a header by hand was not measured with Retain When Saving: it stays greyed as before.
#[test]
fn a_header_typed_by_hand_keeps_retain_when_saving_greyed() {
    let mut h = asked("typed-header", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(4));
    set(&mut h, "header", json!(8));
    assert!(retain_greyed(&h));
}

/// Too big for the file: nothing changes and no alert comes up.
#[test]
fn a_size_too_big_for_the_file_changes_nothing() {
    let cases: [(&str, i64, i64, i64, &str); 2] = [("count-3", 4, 4, 3, "8"), ("16-bits", 8, 2, 1, "16")];
    for (case, width, height, channels, depth) in cases {
        let mut h = asked(case, NOTES);
        put(&mut h, "width", FieldValue::Int(width));
        put(&mut h, "height", FieldValue::Int(height));
        put(&mut h, "channels", FieldValue::Int(channels));
        put(&mut h, "depth", FieldValue::Text(depth.into()));
        let before = fields(&h);
        access_key(&mut h);
        assert_eq!(fields(&h), before, "{case}: no field changes");
        assert!(only_raw_options(&h), "{case}: no alert");
    }
}

#[test]
fn the_access_key_g_presses_guess() {
    let mut h = asked("access-key", NOTES);
    set(&mut h, "width", json!(2));
    put(&mut h, "height", FieldValue::Int(0));
    access_key(&mut h);
    assert_eq!(sizes(&h), [json!(2), json!(8), json!(0)]);
    assert!(only_raw_options(&h));
}

#[test]
fn guess_can_be_reached_and_pressed_with_the_keyboard() {
    let mut h = asked("keyboard", NOTES);
    set(&mut h, "width", json!(2));
    put(&mut h, "height", FieldValue::Int(0));
    h.get_by_label("Guess").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(sizes(&h), [json!(2), json!(8), json!(0)]);
    assert!(only_raw_options(&h), "Enter on Guess doesn't confirm the dialog");
    assert!(!h.get_by_label("Guess").accesskit_node().is_disabled());
}

#[test]
fn ok_after_guess_opens_the_file_with_the_values_the_fields_show() {
    let mut h = asked("ok-height", NOTES);
    set(&mut h, "width", json!(2));
    put(&mut h, "height", FieldValue::Int(0));
    press(&mut h);
    let id = dialog(&h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (2, 8));
    assert_eq!(gray_bytes(h.state()), NOTES);

    let mut h = asked("ok-header", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(4));
    press(&mut h);
    let id = dialog(&h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (2, 4));
    assert_eq!(gray_bytes(h.state()), &NOTES[8..], "the 8 header bytes are skipped");
}

/// Not measured: Guess with a header above 0, with Width blank and Height set, and with a blank side the bytes
/// don't fill in whole rows. Each keeps every field as it is, with no alert.
#[test]
fn guess_changes_nothing_in_the_cases_not_measured() {
    let cases: [(&str, i64, i64, i64); 4] = [("header-blank", 0, 0, 4), ("header-set", 2, 4, 4), ("width-blank", 0, 2, 0), ("uneven", 3, 0, 0)];
    for (case, width, height, header) in cases {
        let mut h = asked(case, NOTES);
        put(&mut h, "width", FieldValue::Int(width));
        put(&mut h, "height", FieldValue::Int(height));
        put(&mut h, "header", FieldValue::Int(header));
        let before = fields(&h);
        access_key(&mut h);
        assert_eq!(fields(&h), before, "{case}: no field changes");
        assert!(only_raw_options(&h), "{case}: no alert");
    }
}

/// Hostile field values (negative, past every limit) make Guess change nothing or fill in a fitting value, never
/// panic or raise an alert. Values past what Raw Options takes change no field; negative sides and header read as
/// 0, as OK reads them, so Guess fills in the 4 × 4 the 16 bytes make and leaves the rest as typed.
#[test]
fn guess_with_hostile_fields_raises_no_alert() {
    let cases: [(&str, i64, i64, i64, i64); 4] =
        [("huge", i64::MAX, 0, 1, 0), ("negative", -5, -5, 1, -5), ("huge-channels", 2, 0, i64::MAX, 0), ("huge-header", 2, 4, 1, i64::MAX)];
    for (case, width, height, channels, header) in cases {
        let mut h = asked(case, NOTES);
        put(&mut h, "width", FieldValue::Int(width));
        put(&mut h, "height", FieldValue::Int(height));
        put(&mut h, "channels", FieldValue::Int(channels));
        put(&mut h, "header", FieldValue::Int(header));
        let mut expected = fields(&h);
        if case == "negative" {
            expected["width"] = json!(4);
            expected["height"] = json!(4);
        }
        press(&mut h);
        assert_eq!(fields(&h), expected, "{case}: the fields Guess leaves");
        assert!(only_raw_options(&h), "{case}: no alert");
    }
    let mut h = asked("bad-depth", NOTES);
    put(&mut h, "depth", FieldValue::Text("not a depth".into()));
    let before = fields(&h);
    press(&mut h);
    assert_eq!(fields(&h), before, "bad-depth: no field changes");
    assert!(only_raw_options(&h));
}
