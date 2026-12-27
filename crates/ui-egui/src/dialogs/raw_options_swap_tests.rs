//! Raw Options' Swap button (#29366): it exchanges Width and Height, keeps the dialog open, leaves the other fields
//! alone, takes Alt+S, and OK opens the file with the size the fields show.

use super::tests::{H, NOTES, dialog, fields, gray_bytes, harness, notes_file, open_as_raw, set};
use super::*;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};

/// Raw Options open on a file of `bytes`, in a temp folder of its own (`swap-` keeps it apart from other tests' cases).
fn asked(case: &str, bytes: &[u8]) -> H {
    let path = notes_file(&format!("swap-{case}"), bytes);
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    h
}

/// Presses the Swap button with the pointer.
fn swap(h: &mut H) {
    h.get_by_label("Swap").click();
    h.run_steps(3);
}

/// The open dialog's width, height and the fields Swap leaves alone.
fn sizes(h: &H) -> [Value; 2] {
    let f = fields(h);
    [f["width"].clone(), f["height"].clone()]
}

/// Every open dialog is Raw Options: Swap raised no alert.
fn only_raw_options(h: &H) -> bool {
    let open = h.state().framework.dialogs.open_dialogs();
    open.len() == 1 && open.iter().all(|d| d.key.as_deref() == Some(KIND))
}

#[test]
fn swap_exchanges_width_and_height_and_keeps_the_dialog_open() {
    let mut h = asked("swap", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(8));
    set(&mut h, "header", json!(0));
    let others = |h: &H| {
        let f = fields(h);
        ["channels", "interleaved", "transparency", "depth", "byteOrder", "header", "retain"].map(|k| f[k].clone())
    };
    let before = others(&h);
    swap(&mut h);
    assert_eq!(sizes(&h), [json!(8), json!(2)]);
    assert_eq!(others(&h), before, "the other fields don't change");
    assert!(only_raw_options(&h), "the dialog stays open and shows no alert");
    swap(&mut h);
    assert_eq!(sizes(&h), [json!(2), json!(8)], "a second Swap turns them back");
}

#[test]
fn ok_after_swap_opens_the_file_with_the_size_the_fields_show() {
    let mut h = asked("ok", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(8));
    swap(&mut h);
    let id = dialog(&h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (8, 2));
    assert_eq!(gray_bytes(h.state()), NOTES);
}

/// The access key S: Alt+S on Windows and Linux; on macOS, where Option types a character, the plain letter while a
/// button, not a text field, holds the focus.
#[test]
fn the_access_key_s_presses_swap() {
    let mut h = asked("access-key", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(8));
    let modifiers = if cfg!(target_os = "macos") {
        h.get_by_label("Cancel").focus();
        h.run_steps(2);
        Modifiers::NONE
    } else {
        Modifiers::ALT
    };
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::S, physical_key: Some(Key::S), pressed, repeat: false, modifiers });
    }
    h.run_steps(3);
    assert_eq!(sizes(&h), [json!(8), json!(2)]);
    assert!(only_raw_options(&h));
}

#[test]
fn swap_can_be_reached_and_pressed_with_the_keyboard() {
    let mut h = asked("keyboard", NOTES);
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(8));
    h.get_by_label("Swap").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(sizes(&h), [json!(8), json!(2)]);
    assert!(only_raw_options(&h), "Enter on Swap doesn't confirm the dialog");
    assert!(!h.get_by_label("Swap").accesskit_node().is_disabled());
}

/// Not measured: Swap with a blank side. The values swap as they are, so the blank moves along with the number.
/// A file of 17 bytes proposes no size, so both sides start as 0, which is what a blank field holds today (#29362).
#[test]
fn swap_with_a_blank_side_moves_the_blank() {
    let mut h = asked("blank", b"hello world 12345");
    let start = sizes(&h);
    swap(&mut h);
    assert_eq!(sizes(&h), [start[1].clone(), start[0].clone()], "two blank sides stay as they are");
    set(&mut h, "height", json!(3));
    let [width, height] = sizes(&h);
    swap(&mut h);
    assert_eq!(sizes(&h), [height, width], "the number moves and the blank takes its place");
    assert_eq!(fields(&h)["width"], json!(3));
    assert!(only_raw_options(&h), "no alert");
}

/// Sides at the pixel limit swap without a range alert or a panic.
#[test]
fn swap_with_the_largest_values_raises_no_alert() {
    let bytes = vec![0; MAX_SIDE as usize + 1];
    let mut h = asked("huge", &bytes);
    set(&mut h, "width", json!(MAX_SIDE));
    set(&mut h, "height", json!(1));
    swap(&mut h);
    assert_eq!(sizes(&h), [json!(1), json!(MAX_SIDE)]);
    assert!(only_raw_options(&h));
}
