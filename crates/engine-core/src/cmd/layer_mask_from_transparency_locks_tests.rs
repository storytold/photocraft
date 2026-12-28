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
            s.execute(FROM_ALPHA, json!({})).unwrap();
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

#[test]
fn from_transparency_naming_a_layer_is_judged_on_that_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let named = json!({"layer": s.active().unwrap().active_layer.unwrap().0});
    s.execute("layer.new.layer", json!({})).unwrap();
    let locked = json!({"layer": s.active().unwrap().active_layer.unwrap().0});
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();

    // The active layer is locked, the named one isn't.
    assert!(!s.is_enabled(FROM_ALPHA));
    assert!(s.is_enabled_with(FROM_ALPHA, &named), "{:?}", s.disabled_reason_with(FROM_ALPHA, &named));
    assert!(!s.is_enabled_with(FROM_ALPHA, &json!({"layer": u64::MAX})));
    s.execute(FROM_ALPHA, named.clone()).unwrap();

    // And the other way round.
    s.execute("layer.select", named).unwrap();
    assert!(!s.is_enabled_with(FROM_ALPHA, &locked));
    assert!(s.execute(FROM_ALPHA, locked).is_err());
}
