use serde_json::json;

const FROM_ALPHA: &str = "layer.layerMask.fromTransparency";

// #30514
#[test]
fn from_transparency_respects_the_layers_own_pixel_locks() {
    for lock in ["transparency", "pixels", "position", "all"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 12, "height": 12})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.lockLayers", json!({(lock): true})).unwrap();
        if lock != "all" {
            assert!(s.is_enabled("layer.layerMask.revealAll"), "{lock}");
            assert!(s.is_enabled("layer.layerMask.hideAll"), "{lock}");
        }
        if lock == "position" {
            assert!(s.is_enabled(FROM_ALPHA));
            s.execute("layer.hideLayers", json!({})).unwrap();
            assert!(s.is_enabled(FROM_ALPHA));
            continue;
        }
        let d = s.active().unwrap();
        let (before, steps) = (d.doc.clone(), d.history.past_len());
        assert!(!s.is_enabled(FROM_ALPHA), "{lock}");
        assert!(s.execute(FROM_ALPHA, json!({})).is_err());
        let d = s.active().unwrap();
        assert_eq!(d.doc, before);
        assert_eq!(d.history.past_len(), steps);
    }
}
