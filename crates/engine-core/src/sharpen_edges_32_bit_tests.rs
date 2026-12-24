use serde_json::json;

const EDGES: &str = "filter.sharpen.sharpenEdges";
const LAST: &str = "filter.lastFilter";

#[test]
fn sharpen_edges_and_repeat_follow_the_current_rgb_depth() {
    for smart in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(EDGES, json!({})).unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        if smart {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }

        let before = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        for id in [EDGES, LAST] {
            assert!(!s.is_enabled(id), "{id} on smart={smart}");
            assert!(s.execute(id, json!({})).unwrap_err().to_string().contains("32-bit"));
            assert_eq!(s.active().unwrap().doc, before);
            assert_eq!(s.active().unwrap().history.past_len(), past);
        }
        assert!(s.is_enabled("filter.sharpen.sharpen"));
        assert!(s.is_enabled("filter.sharpen.sharpenMore"));

        s.execute("image.mode.bits16", json!({})).unwrap();
        assert!(s.is_enabled(EDGES));
        s.execute(LAST, json!({})).unwrap();
    }
}

#[test]
fn sharpen_edges_checks_the_resolved_target_and_other_repeats_stay_available() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32})).unwrap();
    s.execute("filter.sharpen.sharpen", json!({})).unwrap();
    assert!(s.is_enabled(LAST));
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(EDGES));
    assert!(!s.is_enabled_with(EDGES, &json!({"target": "pixels"})));
}
