use serde_json::json;

const BLANK: &str = "layer.videoLayers.newBlankVideoLayer";

fn document(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s
}

#[test]
fn blank_video_refusal_names_the_mode_and_leaves_the_document_untouched() {
    let mut indexed = document("rgb", 8);
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact"})).unwrap();
    let mut bitmap = document("grayscale", 8);
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();

    for (mut s, mode) in [(indexed, "Indexed Color"), (bitmap, "Bitmap")] {
        let d = s.active().unwrap();
        let (before, steps) = (d.doc.clone(), d.history.past_len());
        let reason = s.disabled_reason(BLANK).unwrap();
        assert!(reason.contains(mode), "{reason}");
        assert!(matches!(s.execute(BLANK, json!({})), Err(crate::EngineError::Disabled(_, why)) if why == reason));
        let d = s.active().unwrap();
        assert_eq!(d.doc, before);
        assert_eq!(d.history.past_len(), steps);
    }
}

#[test]
fn blank_video_still_creates_a_layer_in_supported_modes() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("grayscale", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        s.execute(BLANK, json!({})).unwrap();
        let d = s.active().unwrap();
        assert!(d.doc.layer(d.active_layer.unwrap()).unwrap().video.is_some(), "{mode} {depth}");
    }
}
