use serde_json::json;

const NTSC: &str = "filter.video.ntscColors";
const LAST: &str = "filter.lastFilter";

/// A document with a saturated red layer and one alpha channel.
fn session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "backgroundColor", "backgroundColor": [1.0, 0.0, 0.0]})).unwrap();
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

fn assert_refused(s: &mut crate::Session, id: &str, params: serde_json::Value) {
    let doc = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();
    let err = s.execute(id, params).unwrap_err().to_string();
    assert!(err.contains("every colour channel"), "{err}");
    assert_eq!(s.active().unwrap().doc, doc);
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn ntsc_colors_is_refused_on_an_alpha_channel_or_one_colour_channel() {
    for channel in [json!({"alpha": 0}), json!("red"), json!("green"), json!("blue")] {
        let mut s = session();
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        assert!(!s.is_enabled(NTSC), "{channel}");
        assert_refused(&mut s, NTSC, json!({}));
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(s.is_enabled(NTSC), "composite after {channel}");
        s.execute(NTSC, json!({})).unwrap();
    }
}

#[test]
fn a_target_named_in_the_call_is_refused_too() {
    let mut s = session();
    for target in [json!({"channel": 0}), json!({"color": 0}), json!({"colors": [2]})] {
        assert!(!s.is_enabled_with(NTSC, &json!({"target": target})), "{target}");
        assert_refused(&mut s, NTSC, json!({"target": target}));
    }
    assert!(s.is_enabled_with(NTSC, &json!({"target": {"colors": [0, 1]}})), "two colour channels stay enabled");
    s.execute(NTSC, json!({"target": {"colors": [0, 1]}})).unwrap();
    s.execute(NTSC, json!({"target": {"colors": [0, 1, 2]}})).unwrap();
}

/// `command.list` reports NTSC Colors as `is_enabled` does.
fn listed_enabled(s: &mut crate::Session, id: &str) -> bool {
    let list = s.execute("command.list", json!({})).unwrap();
    list.as_array().unwrap().iter().find(|row| row["id"] == id).unwrap()["enabled"].as_bool().unwrap()
}

#[test]
fn command_list_follows_the_same_rule() {
    let mut s = session();
    assert!(listed_enabled(&mut s, NTSC));
    for channel in [json!("red"), json!({"alpha": 0})] {
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        assert!(!listed_enabled(&mut s, NTSC), "{channel}");
        assert!(listed_enabled(&mut s, "filter.blur.gaussianBlur"), "{channel}");
    }
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(listed_enabled(&mut s, NTSC));
}

#[test]
fn last_filter_repeating_ntsc_colors_follows_the_same_rule() {
    let mut s = session();
    s.execute(NTSC, json!({})).unwrap();
    assert!(s.is_enabled(LAST));
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert!(!s.is_enabled(LAST));
    assert_refused(&mut s, LAST, json!({}));
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    assert!(!s.is_enabled(LAST));
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute(LAST, json!({})).unwrap();
}

#[test]
fn other_targets_and_other_filters_keep_todays_behaviour() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert!(s.is_enabled("filter.blur.gaussianBlur"));
    s.execute("filter.sharpen.sharpen", json!({})).unwrap();
    assert!(s.is_enabled(LAST), "Last Filter repeating another filter");
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.is_enabled(NTSC), "a targeted layer mask is not measured and stays enabled");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(NTSC), "Quick Mask stays enabled");
}
