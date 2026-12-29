use serde_json::json;

const DESPECKLE: &str = "filter.noise.despeckle";
const LAST: &str = "filter.lastFilter";

#[test]
fn despeckle_and_repeat_follow_rgb_depth_without_changing_the_layer() {
    for smart in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":12,"height":8,"depth":16})).unwrap();
        s.execute(DESPECKLE, json!({})).unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        if smart {
            s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        }
        let doc = s.active().unwrap().doc.clone();
        let before = s.active().unwrap().history.past_len();
        for id in [DESPECKLE, LAST] {
            assert!(s.disabled_reason(id).unwrap().contains("32-bit"));
            assert!(s.execute(id, json!({})).unwrap_err().to_string().contains("32-bit"));
            assert_eq!(s.active().unwrap().history.past_len(), before);
            assert!(s.active().unwrap().doc == doc);
        }
        assert!(s.is_enabled("filter.noise.addNoise"));
        s.execute("image.mode.bits8", json!({})).unwrap();
        assert!(s.is_enabled(DESPECKLE));
        s.execute(LAST, json!({})).unwrap();
    }
}

#[test]
fn repeat_checks_the_current_target_and_filter() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8,"height":8})).unwrap();
    s.execute(DESPECKLE, json!({})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on":true})).unwrap();
    assert!(s.is_enabled(DESPECKLE));
    assert!(s.is_enabled(LAST));
    assert!(!s.is_enabled_with(LAST, &json!({"target":"pixels"})));
    s.execute("select.editInQuickMaskMode", json!({"on":false})).unwrap();
    s.execute("filter.noise.addNoise", json!({"amount":1})).unwrap();
    s.execute(LAST, json!({})).unwrap();
}
