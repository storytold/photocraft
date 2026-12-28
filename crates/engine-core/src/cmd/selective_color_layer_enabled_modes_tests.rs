use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::json;

const CMD: &str = "layer.newAdjustmentLayer.selectiveColor";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8, "mode":mode, "depth":depth, "background":"white"})).unwrap();
    s
}

#[test]
fn selective_color_refuses_unsupported_layer_modes_before_editing() {
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette":"exact", "forced":"none", "dither":"none"})).unwrap();
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method":"threshold"})).unwrap();
    let mut multi = document("rgb", 8);
    multi.execute("image.mode.multichannel", json!({})).unwrap();
    for (mut s, label) in [
        (document("lab", 8), "Lab mode"),
        (document("grayscale", 16), "Grayscale mode"),
        (indexed, "Indexed Color mode"),
        (bitmap, "Bitmap mode"),
        (multi, "Multichannel mode"),
    ] {
        // An undone step leaves a redo state that a refusal must keep.
        s.execute("select.all", json!({})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        let d = s.active().unwrap();
        assert!(d.history.can_redo(), "{label}: needs a redo state to check");
        let (doc, history) = (d.doc.clone(), d.history.entries());
        assert!(!s.is_enabled(CMD), "unexpectedly enabled in {label}");
        let err = s.execute(CMD, json!({})).unwrap_err();
        assert!(matches!(&err, crate::EngineError::Disabled(_, reason) if reason == &format!("not available in {label}")), "{label}: {err}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{label}: touched the document");
        assert_eq!(s.active().unwrap().history.entries(), history, "{label}: touched History");
        assert!(s.active().unwrap().history.can_redo(), "{label}: refusal dropped the redo state");
    }
}

#[test]
fn selective_color_still_creates_rgb_and_cmyk_layers() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8)] {
        let mut s = document(mode, depth);
        let made = s.execute(CMD, json!({"colors":"reds", "black":10})).unwrap();
        let id = LayerId(made["layer"].as_u64().unwrap());
        let layer = s.active().unwrap().doc.layer(id).unwrap();
        assert!(matches!(layer.content, LayerContent::Adjustment(Adjustment::SelectiveColor { .. })));
    }
}
