//! Raw Options asks before it opens an image smaller than the file (#29370).

use super::tests::{H, NOTES, dialog, fields, gray_bytes, harness, notes_file, open_as_raw, set};
use super::*;

/// Answers Raw Options with OK.
fn confirm(h: &mut H) {
    let id = dialog(h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

#[test]
fn ok_with_a_size_that_leaves_bytes_over_asks_first() {
    let path = notes_file("misfit", NOTES);
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    set(&mut h, "width", json!(3));
    set(&mut h, "height", json!(3));
    set(&mut h, "header", json!(4));
    let typed = fields(&h);

    // Cancel returns to the dialog with what was typed.
    confirm(&mut h);
    assert!(dialog(&h).is_none());
    let question = crate::dialogs::alerts::prompt_tagged::<SmallerImage>(h.state()).expect("the question is open");
    assert!(h.state().session.documents().is_empty(), "nothing opens before the answer");
    crate::dialogs::testing::cancel(h.state_mut(), question).unwrap();
    h.run_steps(3);
    assert_eq!(fields(&h), typed);
    assert!(h.state().session.documents().is_empty());

    // OK opens the first bytes after the header.
    confirm(&mut h);
    let question = crate::dialogs::alerts::prompt_tagged::<SmallerImage>(h.state()).expect("asked again");
    crate::dialogs::testing::confirm(h.state_mut(), question).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    assert_eq!(gray_bytes(h.state()), &NOTES[4..13]);
}

/// The size the dialog started with fitted the file exactly.
#[test]
fn a_file_that_grew_while_the_dialog_was_open_asks_too() {
    let path = notes_file("grew", NOTES);
    let mut h = harness();
    open_as_raw(&mut h, &path).unwrap();
    std::fs::write(&path, [NOTES, b"!"].concat()).unwrap();
    confirm(&mut h);
    assert!(crate::dialogs::alerts::prompt_tagged::<SmallerImage>(h.state()).is_some(), "the question is open");
    assert!(h.state().session.documents().is_empty(), "nothing opens before the answer");
}
