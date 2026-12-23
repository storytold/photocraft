//! `history.selectState` brings back the targeted channel and the eyes of the states it passes, as Undo and Redo do one
//! state at a time.

use serde_json::{Value, json};

use crate::Session;
use crate::channel_cmds::ChannelTarget;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s
}

/// Three alpha channels with only the eyes of "B" and the colours on, and "C" targeted.
fn three_channels() -> Session {
    let mut s = session();
    for name in ["A", "B", "C"] {
        s.execute("channel.new", json!({"name": name})).unwrap();
    }
    for (channel, visible) in [("composite", true), ("B", true), ("C", false)] {
        s.execute("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
    }
    s
}

fn run(s: &mut Session, steps: &[(&str, Value)]) {
    for (command, params) in steps {
        s.execute(command, params.clone()).unwrap();
    }
}

/// A state without a view of its own, between and after the others.
fn marquee() -> (&'static str, Value) {
    ("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10}))
}

/// What the Channels panel shows: the target, whether every ink is it, the eyes of the colours and of the other
/// channels, and whether the layer's own icon is targeted.
fn shown(s: &Session) -> (ChannelTarget, bool, Vec<bool>, Vec<(String, bool)>, bool) {
    let st = s.active().unwrap();
    let v = &st.channel_view;
    let colors = (0..3).map(|k| v.color_visible(k)).collect();
    let others = st.doc.channels.iter().enumerate().map(|(i, c)| (c.name.clone(), v.alpha_shown(i))).collect();
    (v.target, v.all_inks, colors, others, v.adjustment_icon == st.active_layer)
}

fn select(s: &mut Session, state: usize) {
    s.execute("history.selectState", json!({"state": state})).unwrap();
}

/// Goes `steps` states back and forward again, one at a time and then in one jump each way: both leave the same view.
/// Returns the target and the shown channels at the earlier state.
fn jump_like_steps(s: &mut Session, steps: usize) -> (ChannelTarget, Vec<String>) {
    let start = s.active().unwrap().clone();
    (0..steps).for_each(|_| assert!(s.undo()));
    let back = shown(s);
    (0..steps).for_each(|_| assert!(s.redo()));
    let forward = shown(s);
    *s.active_mut().unwrap() = start;
    let past = s.active().unwrap().history.past_len();
    let revision = s.active().unwrap().revision;
    select(s, past - steps);
    assert_eq!(shown(s), back, "{steps} states back");
    assert_eq!(s.active().unwrap().revision, revision + 1, "one revision");
    select(s, past);
    assert_eq!(shown(s), forward, "{steps} states forward");
    (back.0, back.3.into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect())
}

#[test]
fn jumping_over_new_channels_returns_to_the_colour_channel() {
    let mut s = session();
    run(&mut s, &[("channel.target", json!({"channel": "red"})), ("channel.new", json!({})), marquee(), ("channel.new", json!({}))]);
    assert_eq!(jump_like_steps(&mut s, 3).0, ChannelTarget::Color(0));
}

#[test]
fn jumping_over_a_deleted_channel_returns_target_and_eyes_to_their_channels() {
    let mut s = three_channels();
    run(&mut s, &[("channel.delete", json!({"channel": "A"})), marquee()]);
    assert_eq!(jump_like_steps(&mut s, 2), (ChannelTarget::Alpha(2), vec!["B".to_owned()]));
}

#[test]
fn jumping_over_a_new_channel_order_returns_target_and_eyes_to_their_channels() {
    let mut s = three_channels();
    run(&mut s, &[("channel.move", json!({"channel": "C", "to": 0})), marquee(), ("channel.move", json!({"channel": "B", "to": 0}))]);
    assert_eq!(jump_like_steps(&mut s, 3), (ChannelTarget::Alpha(2), vec!["B".to_owned()]));
}

#[test]
fn jumping_over_the_multichannel_conversion_returns_to_the_colours() {
    for (channel, target) in [("green", ChannelTarget::Color(1)), ("composite", ChannelTarget::Composite)] {
        let mut s = session();
        run(&mut s, &[("channel.target", json!({"channel": channel})), ("image.mode.multichannel", json!({})), marquee()]);
        assert_eq!(jump_like_steps(&mut s, 2).0, target, "from {channel}");
    }
}

/// The states on both sides hold the same channels, but the colours shown differ: the whole canvas is drawn again.
#[test]
fn a_jump_that_only_changes_the_eyes_redraws_the_canvas() {
    let mut s = session();
    run(&mut s, &[("channel.target", json!({"channel": "red"})), ("channel.new", json!({})), ("channel.delete", json!({}))]);
    let past = s.active().unwrap().history.past_len();
    let before = shown(&s);
    select(&mut s, past - 2);
    assert_ne!(shown(&s), before);
    let st = s.active().unwrap();
    assert!(st.last_damage.is_none_or(|damage| damage == st.doc.bounds()), "{:?}", st.last_damage);
}

/// A state passed on the way holds no layer mask: the target the mask had is dropped there, as repeated Undo does, and
/// stays dropped when a state with a mask is reached again.
#[test]
fn jumping_over_a_state_without_the_layer_mask_drops_the_mask_target() {
    let mut s = session();
    run(&mut s, &[("layer.duplicate", json!({})), ("layer.layerMask.revealAll", json!({}))]);
    run(&mut s, &[("layer.layerMask.delete", json!({})), ("layer.layerMask.revealAll", json!({}))]);
    run(&mut s, &[("channel.target", json!({"channel": "mask"})), ("channel.new", json!({}))]);
    let steps = 3;
    let past = s.active().unwrap().history.past_len();
    let start = s.active().unwrap().clone();
    (0..steps).for_each(|_| assert!(s.undo()));
    let back = shown(&s);
    *s.active_mut().unwrap() = start;
    select(&mut s, past - steps);
    assert_eq!(shown(&s), back);
    assert_eq!(back.0, ChannelTarget::Composite);
}
