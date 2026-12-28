use serde_json::json;

const HSB: &str = "filter.other.hsbHsl";
const LAST: &str = "filter.lastFilter";

/// A saturated red layer with a layer mask and an alpha channel, the composite targeted.
fn session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "backgroundColor", "backgroundColor": [1.0, 0.0, 0.0]})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

fn assert_refused(s: &mut crate::Session, id: &str, params: serde_json::Value) {
    let doc = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();
    let err = s.execute(id, params).unwrap_err().to_string();
    assert!(err.contains("three colour channels"), "{err}");
    assert_eq!(s.active().unwrap().doc, doc);
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn hsb_hsl_is_refused_on_a_layer_mask_or_one_colour_channel() {
    for channel in [json!("mask"), json!("red"), json!("green"), json!("blue")] {
        let mut s = session();
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        assert!(!s.is_enabled(HSB), "{channel}");
        assert_refused(&mut s, HSB, json!({}));
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(s.is_enabled(HSB), "composite after {channel}, on a layer that has a mask");
        s.execute(HSB, json!({})).unwrap();
    }
}

#[test]
fn a_target_named_in_the_call_is_refused_too() {
    let mut s = session();
    for target in [json!("mask"), json!({"color": 0}), json!({"colors": [1]})] {
        assert!(!s.is_enabled_with(HSB, &json!({"target": target})), "{target}");
        assert_refused(&mut s, HSB, json!({"target": target}));
    }
    s.execute(HSB, json!({"target": {"colors": [0, 1, 2]}})).unwrap();
}

#[test]
fn last_filter_repeating_hsb_hsl_follows_the_same_rule() {
    let mut s = session();
    s.execute(HSB, json!({})).unwrap();
    assert!(s.is_enabled(LAST));
    for channel in [json!("red"), json!("mask")] {
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        assert!(!s.is_enabled(LAST), "{channel}");
        assert_refused(&mut s, LAST, json!({}));
    }
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute(LAST, json!({})).unwrap();
}

#[test]
fn alpha_channels_the_quick_mask_and_other_filters_keep_todays_behaviour() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert!(s.is_enabled(HSB), "an alpha channel is not measured and stays enabled");
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert!(s.is_enabled("filter.blur.gaussianBlur"));
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.is_enabled("filter.blur.gaussianBlur"));
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(HSB), "Quick Mask stays enabled");
}
