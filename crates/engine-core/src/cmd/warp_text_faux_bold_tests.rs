//! #32432: `type.warpText` can remove Faux Bold in the step that applies the warp.

use photocraft_doc::LayerContent;
use serde_json::json;

use crate::Session;

/// Whether the active type layer is warped, and Faux Bold for each of its runs.
fn state(s: &Session) -> (bool, Vec<bool>) {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Text(t) => (t.warp.is_some(), t.char_runs().iter().map(|run| run.style.faux_bold).collect()),
        _ => panic!("a type layer"),
    }
}

#[test]
fn removing_faux_bold_and_the_warp_are_one_step_and_a_plain_warp_keeps_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 60, "text": "Warp", "size": 24})).unwrap();
    s.execute("type.setStyle", json!({"fauxBold": true})).unwrap();
    // A second run: Faux Bold goes from the whole text, not only from the first run.
    s.execute("type.setStyle", json!({"range": [2, 4], "underline": true})).unwrap();
    let steps = |s: &Session| s.active().unwrap().history.entries().len();
    let before = steps(&s);

    s.execute("type.warpText", json!({"style": "arc", "removeFauxBold": true})).unwrap();
    assert_eq!((state(&s), steps(&s)), ((true, vec![false, false]), before + 1));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Warp Text"));
    assert!(s.undo());
    assert_eq!(state(&s), (false, vec![true, true]), "one undo brings back both");

    s.execute("type.warpText", json!({"style": "arc"})).unwrap();
    assert_eq!(state(&s), (true, vec![true, true]));
}
