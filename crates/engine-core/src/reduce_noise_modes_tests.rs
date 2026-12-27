use serde_json::json;

const NOISE: &str = "filter.noise.reduceNoise";
const LAST: &str = "filter.lastFilter";

#[test]
fn reduce_noise_and_repeat_follow_the_current_rgb_depth() {
    for smart in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(NOISE, json!({})).unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        if smart {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }

        let before = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        for id in [NOISE, LAST] {
            assert!(!s.is_enabled(id), "{id} on smart={smart}");
            assert!(s.execute(id, json!({})).unwrap_err().to_string().contains("32-bit"), "{id}");
            assert_eq!(s.active().unwrap().doc, before);
            assert_eq!(s.active().unwrap().history.past_len(), past);
        }
        assert!(s.is_enabled("filter.noise.despeckle") || s.is_enabled("filter.blur.gaussianBlur"));

        s.execute("image.mode.bits16", json!({})).unwrap();
        assert!(s.is_enabled(NOISE));
        s.execute(LAST, json!({})).unwrap();
    }
}

#[test]
fn reduce_noise_checks_the_resolved_target_and_other_repeats_stay_available() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32})).unwrap();
    s.execute("filter.sharpen.sharpen", json!({})).unwrap();
    assert!(s.is_enabled(LAST));
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(NOISE));
    assert!(!s.is_enabled_with(NOISE, &json!({"target": "pixels"})));
}

/// Asking to rasterize a type layer first rasterizes nothing: the 32-bit refusal comes before the rasterize step.
#[test]
fn rasterize_before_reduce_noise_in_32_bit_is_refused_before_rasterizing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "depth": 32})).unwrap();
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    for id in [NOISE, "filter.sharpen.sharpenEdges", "filter.noise.despeckle"] {
        let (doc, past, journal) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len(), s.journal.len());
        let err = s.execute(id, json!({"rasterize": true})).expect_err("refused").to_string();
        assert!(err.contains("32-bit"), "{id}: {err}");
        assert!(s.active().unwrap().doc == doc, "{id}: the document is unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{id}: no history state");
        assert_eq!(s.journal.len(), journal, "{id}: no journal entry");
    }
}

#[test]
fn reduce_noise_stays_available_in_other_modes() {
    for mode in ["image.mode.grayscale", "image.mode.lab", "image.mode.cmyk"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(mode, json!({})).unwrap();
        assert!(s.is_enabled(NOISE), "{mode}");
    }
}
