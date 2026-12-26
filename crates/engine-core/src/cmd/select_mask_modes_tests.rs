//! Select and Mask checks the colour mode even when edits create the selection (#31864).

use super::*;

const CMD: &str = "select.refineEdge";

fn document(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

#[test]
fn bitmap_and_indexed_refuse_both_paths_without_an_edit() {
    let mut bitmap = document("gray", 8);
    bitmap.execute("image.mode.bitmap", json!({"method":"threshold"})).unwrap();
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette":"exact","dither":"none","forced":"none"})).unwrap();
    for mut s in [bitmap, indexed] {
        let before = s.active().unwrap().history.current_id();
        let edit = json!({"edits":[{"tool":"brush","points":[[8,8]],"size":4}]});
        let error = s.execute(CMD, edit).unwrap_err();
        assert!(error.to_string().contains("Select and Mask"), "{error}");
        assert_eq!(s.active().unwrap().history.current_id(), before);
        assert!(s.active().unwrap().doc.selection.is_none());

        s.execute("select.all", json!({})).unwrap();
        let selected = s.active().unwrap().history.current_id();
        assert!(!s.is_enabled(CMD));
        assert!(s.execute(CMD, json!({"feather":3})).is_err());
        assert_eq!(s.active().unwrap().history.current_id(), selected);
        assert!(s.active().unwrap().doc.selection.is_some());
    }
}

#[test]
fn supported_modes_keep_the_selection_rule_and_workspace_edit_path() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("cmyk", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        assert!(select_mask_document(&s).is_ok());
        assert!(!s.is_enabled(CMD));
        s.execute(CMD, json!({"edits":[{"tool":"brush","points":[[8,8]],"size":4}]})).unwrap();
        assert!(s.is_enabled(CMD), "{mode} {depth}");
    }
}
