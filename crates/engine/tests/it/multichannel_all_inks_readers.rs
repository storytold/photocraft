//! #19850 review: right after Image › Mode › Multichannel every ink is the target, and the commands
//! that read one channel from the Channels target refuse it with a message instead of acting on the
//! first ink alone, while all rows are highlighted. Naming a channel in the call still works, and
//! Quick Mask on then off gives every ink back.

use photocraft_engine::Session;
use serde_json::json;

fn converted() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Halves"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 32})).unwrap();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "the conversion targets every ink");
    s
}

fn inks(s: &Session) -> usize {
    s.active().unwrap().doc.channels.len()
}

#[test]
fn delete_channel_without_a_channel_refuses_while_every_ink_is_targeted() {
    let mut s = converted();
    let before = inks(&s);
    let err = s.execute("channel.delete", json!({})).unwrap_err().to_string();
    assert!(err.contains("every ink is targeted"), "a clear refusal, got: {err}");
    assert_eq!(inks(&s), before, "no ink was removed");
    assert!(s.active().unwrap().channel_view.all_inks, "the target is unchanged");
    // Naming the channel is unambiguous and still deletes it.
    s.execute("channel.delete", json!({"channel": before - 1})).unwrap();
    assert_eq!(inks(&s), before - 1);
}

#[test]
fn copy_from_the_target_refuses_while_every_ink_is_targeted() {
    let mut s = converted();
    let err = s.execute("edit.copy", json!({})).unwrap_err().to_string();
    assert!(err.contains("every ink is targeted"), "a clear refusal, got: {err}");
    s.execute("edit.copy", json!({"target": {"channel": 1}})).expect("a named ink still copies");
}

#[test]
fn load_selection_from_the_target_refuses_while_every_ink_is_targeted() {
    let mut s = converted();
    for channel in [json!("targeted"), json!({"targeted": true})] {
        let err = s.execute("select.loadSelection", json!({"channel": channel.clone()})).unwrap_err().to_string();
        assert!(err.contains("every ink is targeted"), "{channel}: a clear refusal, got: {err}");
        assert!(s.active().unwrap().doc.selection.is_none(), "{channel}: nothing was selected");
    }
    s.execute("select.loadSelection", json!({"channel": 0})).expect("a named ink still loads");
}

#[test]
fn merge_spot_and_calculations_from_the_target_refuse_while_every_ink_is_targeted() {
    let mut s = converted();
    let err = s.execute("channel.mergeSpot", json!({})).unwrap_err().to_string();
    assert!(err.contains("every ink is targeted"), "Merge Spot: got: {err}");
    let err = s.execute("image.calculations", json!({"source1Channel": {"targeted": true}, "source2Channel": 0})).unwrap_err().to_string();
    assert!(err.contains("every ink is targeted"), "Calculations: got: {err}");
}

#[test]
fn quick_mask_on_then_off_keeps_every_ink_targeted() {
    let mut s = converted();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(!s.active().unwrap().channel_view.all_inks, "Quick Mask is its own target while it is on");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let v = &s.active().unwrap().channel_view;
    assert!(v.all_inks, "every ink is targeted again after Quick Mask (got {:?})", v.target);
    // The rows are still all highlighted: a second round trip behaves the same.
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks);
}

#[test]
fn quick_mask_after_targeting_one_ink_gives_back_that_ink_alone() {
    let mut s = converted();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(!s.active().unwrap().channel_view.all_inks, "one ink stays one ink");
}

#[test]
fn levels_and_curves_from_the_target_refuse_while_every_ink_is_targeted() {
    let s = converted();
    let err = photocraft_engine::channel_cmds::resolve_tone_target(&s, false, &json!({})).unwrap_err().to_string();
    assert!(err.contains("every ink is targeted"), "got: {err}");
    photocraft_engine::channel_cmds::resolve_tone_target(&s, false, &json!({"target": {"channel": 0}})).expect("a named ink still resolves");
    let mut s = s;
    for kind in ["levels", "curves"] {
        assert!(s.execute(&format!("image.adjustments.{kind}"), json!({})).is_err(), "{kind} does not edit the first ink alone");
    }
}
