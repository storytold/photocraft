//! `channel.delete` keeps the last channel of a Multichannel document, whose channels are its image (#28412).

use photocraft_engine::Session;
use serde_json::json;

fn document(mode: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": mode})).unwrap();
    s
}

/// A Multichannel document with only its Cyan ink left, and that ink active.
fn one_ink() -> Session {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    for ink in ["Magenta", "Yellow"] {
        s.execute("channel.delete", json!({"channel": ink})).unwrap();
    }
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    s
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn assert_refused(s: &mut Session, params: serde_json::Value) {
    let history = s.active().unwrap().history.past_len();
    let err = s.execute("channel.delete", params.clone()).unwrap_err().to_string();
    assert!(err.contains("at least one channel"), "{params}: a clear refusal, got: {err}");
    assert_eq!(names(s), ["Cyan"], "{params}: the channel stays");
    assert_eq!(s.active().unwrap().history.past_len(), history, "{params}: no history state");
}

#[test]
fn the_only_channel_is_refused_in_and_out_of_quick_mask() {
    let mut s = one_ink();
    for quick_mask in [false, true] {
        s.execute("select.editInQuickMaskMode", json!({"on": quick_mask})).unwrap();
        assert_eq!(s.active().unwrap().doc.quick_mask.is_some(), quick_mask);
        s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
        for params in [json!({}), json!({"channel": "Cyan"}), json!({"channel": 0})] {
            assert_refused(&mut s, params);
        }
    }
}

#[test]
fn a_call_that_names_no_channel_keeps_its_own_error() {
    let mut s = one_ink();
    for params in [json!({"channel": 5}), json!({"channel": "Magenta"})] {
        let err = s.execute("channel.delete", params.clone()).unwrap_err().to_string();
        assert!(!err.contains("at least one channel"), "{params}: {err}");
    }
}

#[test]
fn an_ink_beside_an_alpha_channel_is_deleted_and_the_alpha_is_then_the_last() {
    let mut s = one_ink();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan"})).unwrap();
    assert_eq!(names(&s), ["Alpha 1"]);
    s.execute("channel.delete", json!({"channel": "Alpha 1"})).unwrap_err();
    assert_eq!(names(&s), ["Alpha 1"]);
}

#[test]
fn other_modes_lose_their_last_alpha_and_spot_channel() {
    for mode in ["rgb", "cmyk", "lab", "grayscale"] {
        for (new, name) in [("channel.new", "Alpha 1"), ("channel.newSpot", "Spot 1")] {
            let mut s = document(mode);
            s.execute(new, json!({"name": name})).unwrap();
            s.execute("channel.delete", json!({"channel": name})).unwrap();
            assert!(names(&s).is_empty(), "{mode}: {name} is deleted");
        }
    }
}
