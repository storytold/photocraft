//! #30832: View › Lock Slices locks the document it was set in, and no other.

use super::*;
use photocraft_doc::DocId;

fn new_document(s: &mut Session) -> DocId {
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("slice.new", json!({"rect": [5, 5, 10, 10]})).unwrap();
    s.active().unwrap().doc.id
}

fn show(s: &mut Session, id: DocId) {
    let at = s.documents().iter().position(|d| d.doc.id == id).unwrap();
    s.set_active(at);
    assert_eq!(s.active().unwrap().doc.id, id);
}

/// Checks the lock of the active document where it is read, and that it stops an edit of the slices.
fn expect_locked(s: &mut Session, locked: bool) {
    assert_eq!(s.slices_locked(), locked);
    assert_eq!(s.execute("slice.list", json!({})).unwrap()["locked"], locked);
    assert_eq!(s.execute("slice.new", json!({"rect": [20, 20, 5, 5]})).is_err(), locked);
}

#[test]
fn the_lock_stays_with_its_document() {
    let mut s = crate::session();
    let a = new_document(&mut s);
    let b = new_document(&mut s);
    show(&mut s, a);
    assert_eq!(s.execute("view.lockSlices", json!({})).unwrap()["locked"], true);
    expect_locked(&mut s, true);
    show(&mut s, b);
    expect_locked(&mut s, false);
    new_document(&mut s);
    expect_locked(&mut s, false);

    // Locking and unlocking the second leaves the first locked.
    show(&mut s, b);
    assert_eq!(s.execute("view.lockSlices", json!({})).unwrap()["locked"], true);
    assert_eq!(s.execute("view.lockSlices", json!({})).unwrap()["locked"], false);
    show(&mut s, a);
    expect_locked(&mut s, true);
}

#[test]
fn the_toggle_is_no_edit_of_the_document() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let state = |s: &Session| s.active().map(|d| (d.history.past_len(), d.is_dirty())).unwrap();
    let before = state(&s);
    assert!(!before.1, "a new document has nothing to save");
    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    assert_eq!(state(&s), before);
}

/// A saved file keeps the id of its document: opening it again finds no lock left behind.
#[test]
fn a_closed_document_opens_unlocked_again() {
    let mut s = crate::session();
    new_document(&mut s);
    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    let index = s.active_index().unwrap();
    let doc = Document::clone(&s.close(index).unwrap().doc);
    let id = doc.id;
    s.add_document(doc, None);
    assert_eq!(s.active().unwrap().doc.id, id);
    expect_locked(&mut s, false);
}

/// Not measured, so as before: the copy of a locked document is locked too, but not together with it.
#[test]
fn a_duplicate_starts_with_the_lock_of_its_source() {
    let mut s = crate::session();
    let source = new_document(&mut s);
    s.execute("view.lockSlices", json!({"on": true})).unwrap();
    s.execute("image.duplicate", json!({})).unwrap();
    assert_ne!(s.active().unwrap().doc.id, source);
    expect_locked(&mut s, true);
    s.execute("view.lockSlices", json!({"on": false})).unwrap();
    show(&mut s, source);
    expect_locked(&mut s, true);
}
