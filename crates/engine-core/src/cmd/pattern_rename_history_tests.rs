//! #31586: renaming a pattern that the open document uses adds no History step, as in the reference application; the
//! document's copy still takes the new name.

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
