//! #31586: renaming a pattern that the open document uses adds no History step, as in the reference application; the
//! document's copy still takes the new name, and the document is modified, so closing it asks to save.

use serde_json::json;

#[test]
fn renaming_a_pattern_the_document_uses_adds_no_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let id = s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap()["pattern"].as_str().unwrap().to_owned();
    let d = s.active().unwrap();
    assert!(d.doc.patterns.iter().any(|q| q.id == id), "the document stores the pattern it uses");
    let (steps, last) = (d.history.past_len(), d.history.undo_label().map(str::to_owned));

    s.execute("pattern.rename", json!({"pattern": id, "name": "Board"})).unwrap();
    let d = s.active().unwrap();
    assert_eq!((d.history.past_len(), d.history.undo_label().map(str::to_owned)), (steps, last), "no History step");
    let copy = d.doc.patterns.iter().find(|q| q.id == id).unwrap();
    assert_eq!(copy.name, "Board", "the document's copy has the new name");
    assert_eq!(s.patterns.items.iter().find(|q| q.id == id).unwrap().name, "Board", "and so has the library");
}

#[test]
fn renaming_a_pattern_a_saved_document_uses_marks_it_modified() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let id = s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap()["pattern"].as_str().unwrap().to_owned();
    s.saved_to("board.psd".into());
    assert!(!s.active().unwrap().is_dirty(), "the document starts saved");
    let steps = s.active().unwrap().history.past_len();

    s.execute("pattern.rename", json!({"pattern": id, "name": "Board"})).unwrap();
    let d = s.active().unwrap();
    assert!(d.is_dirty(), "the renamed copy is an unsaved change");
    assert_eq!(d.history.past_len(), steps, "still no History step");
}

#[test]
fn renaming_a_pattern_the_document_does_not_use_leaves_it_saved() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.saved_to("plain.psd".into());
    let id = s.patterns.items[0].id.clone();
    s.execute("pattern.rename", json!({"pattern": id, "name": "Board"})).unwrap();
    assert!(!s.active().unwrap().is_dirty(), "only the library changed");
}
