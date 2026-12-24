//! `channel.delete` and `channel.mergeSpot` keep the last channel of a Multichannel document, whose channels are its
//! image (#28412).

use photocraft_engine::Session;
use serde_json::json;

fn document(mode: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": mode})).unwrap();
    s
}

/// A Multichannel document with only its Cyan ink left, deleted down from the three the conversion leaves targeted together.
fn one_ink_all_targeted() -> Session {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    for ink in ["Magenta", "Yellow"] {
        s.execute("channel.delete", json!({"channel": ink})).unwrap();
    }
    s
}

/// The same, with Cyan targeted on its own.
fn one_ink() -> Session {
    let mut s = one_ink_all_targeted();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    s
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn assert_refused(s: &mut Session, params: serde_json::Value) {
    let history = s.active().unwrap().history.past_len();
    for command in ["channel.delete", "channel.mergeSpot"] {
        let err = s.execute(command, params.clone()).unwrap_err().to_string();
        assert!(err.contains("at least one channel"), "{command} {params}: a clear refusal, got: {err}");
        assert_eq!(names(s), ["Cyan"], "{command} {params}: the channel stays");
        assert_eq!(s.active().unwrap().history.past_len(), history, "{command} {params}: no history state");
    }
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
    for command in ["channel.delete", "channel.mergeSpot"] {
        for params in [json!({"channel": 5}), json!({"channel": "Magenta"})] {
            let err = s.execute(command, params.clone()).unwrap_err().to_string();
            assert!(!err.contains("at least one channel"), "{command} {params}: {err}");
        }
    }
}

#[test]
fn the_only_ink_is_refused_for_that_reason_while_every_ink_is_targeted() {
    let mut s = one_ink_all_targeted();
    // One ink is a single target, not every ink of several, so no "every ink" state is left to refuse for another reason.
    assert!(!s.active().unwrap().channel_view.all_inks);
    assert_refused(&mut s, json!({}));
}

#[test]
fn both_commands_are_unavailable_only_for_the_last_channel() {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.delete", json!({"channel": "Yellow"})).unwrap();
    for command in ["channel.delete", "channel.mergeSpot"] {
        assert!(s.is_enabled(command), "{command}: two inks are left");
    }
    s.execute("channel.delete", json!({"channel": "Magenta"})).unwrap();
    for command in ["channel.delete", "channel.mergeSpot"] {
        let why = s.disabled_reason(command).unwrap_or_default();
        assert!(why.contains("at least one channel"), "{command}: {why}");
    }
}

#[test]
fn an_ink_beside_an_alpha_channel_is_deleted_and_the_alpha_is_then_the_last() {
    let mut s = one_ink();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan"})).unwrap();
    assert_eq!(names(&s), ["Alpha 1"]);
    let err = s.execute("channel.delete", json!({"channel": "Alpha 1"})).unwrap_err().to_string();
    assert!(err.contains("at least one channel"), "channel.delete Alpha 1: got: {err}");
    assert_eq!(names(&s), ["Alpha 1"]);
}

#[test]
fn a_refused_call_leaves_a_floating_selection_floating() {
    // Merging a spot channel leaves a Background to select on, and the one ink behind it.
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.delete", json!({"channel": "Yellow"})).unwrap();
    s.execute("channel.mergeSpot", json!({"channel": "Magenta"})).unwrap();
    assert_eq!(names(&s), ["Cyan"]);
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "select.float made a floating piece");
    let history = s.active().unwrap().history.past_len();
    for command in ["channel.delete", "channel.mergeSpot"] {
        let calls = [(json!({"channel": "Cyan"}), true), (json!({"channel": 0}), true), (json!({"channel": 3}), false), (json!({"channel": "Magenta"}), false)];
        for (params, last) in calls {
            let err = s.execute(command, params.clone()).unwrap_err().to_string();
            assert_eq!(err.contains("at least one channel"), last, "{command} {params}: {err}");
            assert_eq!(s.active().unwrap().history.past_len(), history, "{command} {params}: the float did not drop");
            assert!(s.active().unwrap().floating.is_some(), "{command} {params}: the piece still floats");
        }
    }
}

#[test]
fn a_delete_without_a_channel_leaves_a_floating_selection_floating() {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.delete", json!({"channel": "Yellow"})).unwrap();
    s.execute("channel.mergeSpot", json!({"channel": "Magenta"})).unwrap();
    // The lone ink stands in for the composite, so the composite target is that ink; the layer mask is a target that is no channel.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "select.float made a floating piece");
    let history = s.active().unwrap().history.past_len();
    let err = s.execute("channel.delete", json!({})).unwrap_err().to_string();
    assert!(err.contains("missing `channel`"), "got: {err}");
    assert_eq!(s.active().unwrap().history.past_len(), history, "the float did not drop");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(names(&s), ["Cyan"]);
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
