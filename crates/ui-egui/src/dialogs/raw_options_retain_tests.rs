//! Raw Options' Retain When Saving (#29377): greyed while Header Size is 0, open above 0, unticked
//! at first; OK passes the choice to `file.openAs`, and the document keeps the header's bytes.

use super::tests::{H, dialog, fields, harness, notes_file, open_as_raw, set};
use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

/// The measured file: 100 header bytes, all 255, then 64 pixel bytes 0, 4, 8, ... 252.
fn measured_file() -> Vec<u8> {
    let mut bytes = vec![255u8; 100];
    bytes.extend((0..64u32).map(|i| (i * 4) as u8));
    bytes
}

fn retain_greyed(h: &H) -> bool {
    h.get_by_label("Retain When Saving").accesskit_node().is_disabled()
}

fn ok(h: &mut H) {
    let id = dialog(h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

#[test]
fn retain_when_saving_is_open_exactly_while_header_size_is_above_0_and_starts_unticked() {
    let path = notes_file("retain-enable", &measured_file());
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    assert_eq!(fields(&h)["retain"], json!(false), "unticked at first");
    assert!(retain_greyed(&h), "greyed at a header of 0");
    for (header, greyed) in [(4, false), (100, false), (0, true), (1, false)] {
        set(&mut h, "header", json!(header));
        assert_eq!(retain_greyed(&h), greyed, "header {header}");
        assert_eq!(fields(&h)["retain"], json!(false), "still unticked at header {header}");
    }
}

#[test]
fn ok_with_the_box_ticked_keeps_the_header_and_unticked_keeps_none() {
    let file = measured_file();
    for (case, tick, kept) in [("ticked", true, Some(100)), ("unticked", false, None)] {
        let path = notes_file(&format!("retain-{case}"), &file);
        let mut h = harness();
        open_as_raw(&mut h, &path).unwrap();
        for (key, value) in [("width", json!(8)), ("height", json!(8)), ("header", json!(100))] {
            set(&mut h, key, value);
        }
        if tick {
            set(&mut h, "retain", json!(true));
        }
        ok(&mut h);
        let app = h.state();
        let st = app.session.active().expect("the file opened");
        assert_eq!(st.raw_header.as_ref().map(|header| header.len()), kept, "{case}");
        if let Some(header) = &st.raw_header {
            assert_eq!(header[..], file[..100]);
        }
        // The recorded step carries the choice, so an action plays back the same.
        let (id, step) = app.session.journal.last().expect("the open is journaled");
        assert_eq!((id.as_str(), &step["retain"], &step["header"]), ("file.openAs", &json!(tick), &json!(100)), "{case}");
    }
}

#[test]
fn the_answer_passes_retain_only_with_a_header() {
    let fields_with = |header: i64, retain: bool| {
        DialogFields::from_pairs([
            ("width", FieldValue::Int(8)),
            ("height", FieldValue::Int(8)),
            ("header", FieldValue::Int(header)),
            ("retain", FieldValue::Bool(retain)),
        ])
    };
    let asked = json!({"path": "a.bin", "as": "raw"});
    assert_eq!(answer(&asked, &fields_with(100, true))["retain"], json!(true));
    assert_eq!(answer(&asked, &fields_with(100, false))["retain"], json!(false));
    assert_eq!(answer(&asked, &fields_with(0, true))["retain"], json!(false), "a header of 0 has nothing to keep");
}
