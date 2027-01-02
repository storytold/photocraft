//! Raw Options' OK with no width or height, or with an image larger than the file: the dialog stays open with the typed
//! values and says why, and opens the file once they are corrected (#29373).

use super::tests::{H, NOTES, dialog, fields, gray_bytes, harness, notes_file, open_as_raw, set};
use super::*;
use egui_kittest::kittest::Queryable;

/// Raw Options open on a file of `bytes`.
fn asked(case: &str, bytes: &[u8]) -> H {
    let path = notes_file(case, bytes);
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    h
}

/// Answers the open dialog with OK; the error is why it stays open.
fn ok(h: &mut H) -> Result<(), String> {
    let id = dialog(h).expect("Raw Options is open");
    let answer = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(3);
    answer
}

/// The open dialog's width, height and header size.
fn typed(h: &H) -> [Value; 3] {
    let f = fields(h);
    ["width", "height", "header"].map(|key| f[key].clone())
}

/// OK is refused with `reason`, shown in the dialog; the values stay and no document opens.
#[track_caller]
fn refused(h: &mut H, reason: &str) {
    let before = typed(h);
    let answer = ok(h).expect_err("OK is held");
    assert!(answer.contains(reason), "{answer}");
    assert!(h.query_by_label_contains(reason).is_some(), "the dialog shows the reason");
    assert_eq!(typed(h), before, "the typed values stay");
    assert!(h.state().session.documents().is_empty());
}

#[test]
fn an_image_larger_than_the_file_keeps_the_dialog_until_it_fits() {
    let mut h = asked("too-large", NOTES);
    set(&mut h, "header", json!(4));
    refused(&mut h, "larger than the file");
    assert_eq!(typed(&h), [json!(4), json!(4), json!(4)]);
    // Corrected in the same dialog, OK opens the file.
    set(&mut h, "height", json!(3));
    ok(&mut h).unwrap();
    assert!(dialog(&h).is_none());
    assert_eq!(gray_bytes(h.state()), &NOTES[4..]);
}

#[test]
fn a_count_or_transparency_the_reader_refuses_keeps_the_dialog() {
    let mut h = asked("refused-count", NOTES);
    for count in [5, 15] {
        set(&mut h, "channels", json!(count));
        refused(&mut h, "Only a Count of 1, 2, 3, 4 or 16");
    }
    set(&mut h, "width", json!(1));
    set(&mut h, "height", json!(1));
    set(&mut h, "channels", json!(16));
    set(&mut h, "transparency", json!(true));
    refused(&mut h, "16 channels can't be read with Last Channel is Transparency");
    // Corrected in the same dialog, OK opens the file.
    set(&mut h, "transparency", json!(false));
    ok(&mut h).unwrap();
    assert!(dialog(&h).is_none());
    assert_eq!(h.state().session.active().unwrap().doc.channels.len(), 13);
}

#[test]
fn a_missing_width_or_height_keeps_the_dialog() {
    // No size is proposed for 17 bytes, and a side once set takes no 0 again, so each side starts from a new dialog.
    for only in ["width", "height"] {
        let mut h = asked(&format!("no-size-{only}"), b"hello world 12345");
        refused(&mut h, "both a width and a height");
        set(&mut h, only, json!(17));
        refused(&mut h, "both a width and a height");
        let id = dialog(&h).unwrap();
        crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
        h.run_steps(3);
        assert!(dialog(&h).is_none(), "Cancel still closes it");
        assert!(h.state().session.documents().is_empty());
    }
}

#[test]
fn the_largest_values_are_refused_as_too_large() {
    // Long enough for both sides to reach the pixel limit.
    let bytes = vec![0; MAX_SIDE as usize + 1];
    let mut h = asked("huge", &bytes);
    for (key, value) in [("width", MAX_SIDE), ("height", MAX_SIDE), ("header", MAX_SIDE)] {
        set(&mut h, key, json!(value));
    }
    refused(&mut h, "larger than the file");
}

#[test]
fn the_command_with_the_fields_reports_its_error_without_a_dialog() {
    let path = notes_file("command", NOTES);
    let mut h = harness();
    let ctx = h.ctx.clone();
    let params = json!({"path": path, "as": "raw", "width": 4, "height": 4, "header": 4});
    let error = crate::menus::invoke(h.state_mut(), &ctx, "file.openAs", params).unwrap_err();
    assert!(error.contains("take 16 bytes, but the file has 12"), "{error}");
    assert!(dialog(&h).is_none());
}
