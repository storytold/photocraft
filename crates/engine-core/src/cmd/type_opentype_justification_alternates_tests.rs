//! #18313: Type › OpenType › Justification Alternates toggles the font's `jalt` feature on the
//! target text, as one History state, and the setting survives a `.pcraft` save and reopen.

use photocraft_doc::{Document, LayerContent, LayerId, TextLayer};
use serde_json::json;

use super::feature_on;
use crate::Session;

const CMD: &str = "type.openType.justificationAlternates";

/// A document with one type layer, and that layer's id.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "kitab kutub", "size": 36})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn text(doc: &Document, id: LayerId) -> &TextLayer {
    match &doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

/// Whether `jalt` is on at each run, in order.
fn jalt_runs(s: &Session, id: LayerId) -> Vec<bool> {
    text(&s.active().unwrap().doc, id).char_runs().iter().map(|r| feature_on(&r.style, "jalt")).collect()
}

#[test]
fn toggling_sets_and_clears_jalt_on_the_target_text() {
    let (mut s, id) = session();
    assert!(jalt_runs(&s, id).iter().all(|on| !on), "new text starts without jalt");
    s.execute(CMD, json!({})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| *on));
    s.execute(CMD, json!({})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| !on));
    // A selected range: only its characters change, and the next toggle reads the range start.
    s.execute(CMD, json!({"layer": id.0, "range": [0, 5]})).unwrap();
    let runs = text(&s.active().unwrap().doc, id).char_runs();
    assert!(feature_on(&runs[0].style, "jalt"));
    assert!(!feature_on(&runs.last().unwrap().style, "jalt"), "outside the range stays off");
    s.execute(CMD, json!({"layer": id.0, "range": [0, 5]})).unwrap();
    assert!(jalt_runs(&s, id).iter().all(|on| !on));
}

#[test]
fn each_toggle_is_one_history_state() {
    let (mut s, id) = session();
    let before = s.active().unwrap().history.entries().len();
    s.execute(CMD, json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), before + 1);
    assert!(s.undo());
    assert!(jalt_runs(&s, id).iter().all(|on| !on), "one undo restores the layout");
    assert!(s.redo());
    assert!(jalt_runs(&s, id).iter().all(|on| *on));
}

#[test]
fn pcraft_keeps_the_setting() {
    let (mut s, id) = session();
    s.execute(CMD, json!({"on": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert!(text(&back, id).char_runs().iter().all(|r| feature_on(&r.style, "jalt")));
}
