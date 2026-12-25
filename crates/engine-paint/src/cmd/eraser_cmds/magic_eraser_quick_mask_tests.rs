//! #31477: in Quick Mask the Magic Eraser is refused before it changes anything; it used to erase the layer behind
//! the mask.

use super::*;

/// A pixel layer filled red, a selection on part of it, in Quick Mask.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#c81e28"})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 20, "height": 20, "antiAlias": false})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s
}

#[test]
fn quick_mask_refuses_the_click_and_changes_nothing() {
    for depth in [8, 16, 32] {
        for target in [None, Some("quickMask")] {
            let mut s = session(depth);
            let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
            let mut p = json!({"x": 4, "y": 4});
            if let Some(t) = target {
                p["target"] = json!(t);
            }
            let err = s.execute("paint.magicEraser", p).unwrap_err().to_string();
            assert_eq!(err, MAGIC_ERASER_QUICK_MASK_ERROR, "{depth}-bit, target {target:?}");
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{depth}-bit, target {target:?}: the layer and the mask are untouched");
            assert_eq!(st.history.past_len(), steps, "{depth}-bit, target {target:?}: no History step");
        }
    }
}

#[test]
fn leaving_quick_mask_or_naming_the_pixels_erases() {
    let mut named = session(8);
    named.execute("paint.magicEraser", json!({"x": 4, "y": 4, "target": "pixels"})).unwrap();
    let mut left = session(8);
    left.execute("select.editInQuickMaskMode", json!({})).unwrap();
    left.execute("select.deselect", json!({})).unwrap();
    left.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap();
    for s in [named, left] {
        let st = s.active().unwrap();
        assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[3], 0.0);
    }
}
