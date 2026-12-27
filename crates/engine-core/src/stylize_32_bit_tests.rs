use serde_json::json;

const FILTERS: [&str; 2] = ["filter.stylize.findEdges", "filter.stylize.solarize"];
const LAST: &str = "filter.lastFilter";

#[test]
fn find_edges_and_solarize_and_their_repeat_follow_the_current_rgb_depth() {
    for filter in FILTERS {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(filter, json!({})).unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        for id in [filter, LAST] {
            assert!(!s.is_enabled(id), "{id} after {filter}");
            assert!(s.execute(id, json!({})).unwrap_err().to_string().contains("not available in 32-bit documents"), "{id} after {filter}");
            assert_eq!(s.active().unwrap().doc, before);
            assert_eq!(s.active().unwrap().history.past_len(), past);
        }
        s.execute("image.mode.bits16", json!({})).unwrap();
        assert!(s.is_enabled(filter) && s.is_enabled(LAST), "{filter} at 16 bit");
        s.execute(LAST, json!({})).unwrap();
        s.execute("image.mode.bits8", json!({})).unwrap();
        assert!(s.is_enabled(filter), "{filter} at 8 bit");
    }
}

#[test]
fn other_filters_and_gray_stay_as_they_are_in_32_bit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32})).unwrap();
    for id in ["filter.pixelate.facet", "filter.pixelate.fragment"] {
        assert!(s.is_enabled(id), "{id}");
    }
    let mut gray = crate::session();
    gray.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": 32})).unwrap();
    for id in FILTERS {
        assert!(gray.is_enabled(id), "{id} in Grayscale 32 bit keeps today's behaviour");
    }
}

#[test]
fn the_32_bit_check_looks_at_the_resolved_target() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32})).unwrap();
    s.execute("filter.pixelate.facet", json!({})).unwrap();
    assert!(s.is_enabled(LAST), "Last Filter repeating Facet stays available");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for id in FILTERS {
        assert!(s.is_enabled(id), "{id} on the Quick Mask keeps today's behaviour");
        assert!(!s.is_enabled_with(id, &json!({"target": "pixels"})), "{id} on pixels");
    }
}
