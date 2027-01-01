//! #29367: Raw Options starts at the last confirmed values when the next file has the same size in bytes.

use serde_json::json;

use super::tests::{H, NOTES, confirm, dialog, fields, harness, notes_file, open_as_raw, set};

/// Opens Raw Options for `path` and returns the Width, Height and Header Size it starts at.
fn start(h: &mut H, path: &str) -> [i64; 3] {
    open_as_raw(h, path).unwrap();
    let shown = fields(h);
    ["width", "height", "header"].map(|key| shown[key].as_i64().unwrap())
}

fn cancel(h: &mut H) {
    let id = dialog(h).expect("Raw Options is open");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

#[test]
fn the_next_file_of_the_same_size_starts_at_the_confirmed_values() {
    let one = notes_file("remember-one", NOTES);
    let other = notes_file("remember-other", b"1234 hello world");
    let larger = notes_file("remember-larger", &[7; 36]);
    let mut h = harness();
    let proposal = start(&mut h, &one);
    set(&mut h, "header", json!(4));
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(6));
    confirm(&mut h);
    assert_eq!(h.state().session.documents().len(), 1);

    assert_eq!(start(&mut h, &other), [2, 6, 4], "another file of the size");
    set(&mut h, "width", json!(3));
    cancel(&mut h);
    assert_eq!(start(&mut h, &one), [2, 6, 4], "Cancel leaves the values alone");
    // An image smaller than the file is refused after OK, so it is no confirmed one.
    set(&mut h, "height", json!(1));
    confirm(&mut h);
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(start(&mut h, &one), [2, 6, 4]);
    cancel(&mut h);

    let [width, height, header] = start(&mut h, &larger);
    assert_eq!((width * height, header), (36, 0), "another size starts at its own proposal");
    confirm(&mut h);
    assert_eq!(start(&mut h, &one), proposal, "only the last confirmed size counts");
}

/// A file that gets shorter while the dialog is open opens with the size it has then, and that size is remembered.
#[test]
fn a_file_changed_under_the_dialog_is_remembered_by_the_size_it_opened_with() {
    let path = notes_file("remember-changed", NOTES);
    let mut h = harness();
    start(&mut h, &path);
    std::fs::write(&path, &NOTES[..12]).unwrap();
    set(&mut h, "width", json!(2));
    set(&mut h, "height", json!(6));
    confirm(&mut h);
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(start(&mut h, &path), [2, 6, 0]);
}
