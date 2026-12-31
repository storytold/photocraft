use crate::Session;
use serde_json::json;

const VIBRANCE: &str = "image.adjustments.vibrance";

fn refused(s: &mut Session) {
    let st = s.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    assert!(!s.is_enabled(VIBRANCE), "{:?} {:?}", doc.mode, doc.depth);
    assert!(s.execute(VIBRANCE, json!({"vibrance": 50})).is_err());
    let st = s.active().unwrap();
    assert_eq!(*st.doc, *doc);
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn unavailable_modes_and_depths_refuse_the_pixel_command() {
    for (mode, depth) in [("rgb", 32), ("grayscale", 8), ("grayscale", 16), ("cmyk", 8), ("lab", 16), ("bitmap", 1)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth})).unwrap();
        refused(&mut s);
    }
    for mode in ["indexedColor", "multichannel"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        refused(&mut s);
    }
}
