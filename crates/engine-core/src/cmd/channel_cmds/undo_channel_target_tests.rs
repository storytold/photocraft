//! Undo of a step that targeted a new alpha channel brings back the channel view from before it:
//! the targeted colour channel and the eyes (#14683).

use super::*;
use crate::channel_cmds::ChannelView;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

/// Red targeted (shown alone), then `command`, then undo: Red is the target again and the only
/// colour channel shown, as before the command.
fn undo_returns_to_red(command: &str, params: Value) {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let before = view(&s);
    assert_eq!(before.target, ChannelTarget::Color(0));
    s.execute(command, params).unwrap();
    assert!(s.undo());
    assert!(doc(&s).channels.is_empty());
    let after = view(&s);
    assert_eq!((after.target, &after.color_hidden), (before.target, &before.color_hidden), "{command}");
    assert_eq!(channels_json(s.active().unwrap()), channels_json_of(before, &s), "{command}");
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The Channels panel as `view` would show the current document.
fn channels_json_of(view: ChannelView, s: &Session) -> Value {
    let mut st = s.active().unwrap().clone();
    st.channel_view = view;
    channels_json(&st)
}

#[test]
fn undo_of_new_channel_targets_the_colour_channel_again() {
    undo_returns_to_red("channel.new", json!({}));
}

#[test]
fn undo_of_calculations_new_channel_targets_the_colour_channel_again() {
    undo_returns_to_red("image.calculations", json!({"result": "newChannel"}));
}

/// From the composite, undo returns to the composite with every colour channel shown, as today.
#[test]
fn undo_from_the_composite_keeps_working() {
    for command in ["channel.new", "image.calculations"] {
        let mut s = session();
        let before = view(&s);
        s.execute(command, json!({})).unwrap();
        assert!(s.undo());
        let after = view(&s);
        assert_eq!(after.target, ChannelTarget::Composite, "{command}");
        assert_eq!(channels_json(s.active().unwrap()), channels_json_of(before, &s), "{command}");
    }
}

/// Redo brings the new channel back, and undo after it returns to Red again.
#[test]
fn undo_after_redo_returns_to_red_again() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    assert!(s.undo());
    assert!(s.redo());
    assert_eq!(doc(&s).channels.len(), 1);
    assert!(s.undo());
    assert_eq!(view(&s).target, ChannelTarget::Color(0));
}

/// Other commands' undo leaves the channel view as it is: a selection made with Red targeted,
/// then Green targeted, undone, keeps Green.
#[test]
fn other_steps_do_not_restore_the_view() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    assert!(s.undo());
    assert_eq!(view(&s).target, ChannelTarget::Color(1));
}

/// New Channel from Red, undone, then a selection made from the same state with Green targeted:
/// undo of the selection lands on the state New Channel started from but undoes the selection, so
/// Green stays targeted.
#[test]
fn undo_of_a_later_step_from_the_same_state_keeps_the_target() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "green"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    assert!(s.undo());
    assert_eq!(view(&s).target, ChannelTarget::Color(1));
}

/// The remembered view stays with the New Channel step: every undo of it, after any number of
/// redos, returns to Red.
#[test]
fn every_undo_of_new_channel_returns_to_red() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    for round in 0..3 {
        assert!(s.undo());
        assert_eq!(view(&s).target, ChannelTarget::Color(0), "undo {round}");
        s.execute("channel.target", json!({"channel": "blue"})).unwrap();
        assert!(s.redo());
        assert_eq!(doc(&s).channels.len(), 1);
    }
}

/// Redo of Delete Channel or Channel Order keeps the target the user picked after the undo
/// (#20748).
#[test]
fn redo_of_delete_or_move_keeps_the_target_picked_after_undo() {
    for (cmd, params) in [("channel.delete", json!({"channel": "Alpha 1"})), ("channel.move", json!({"channel": "Alpha 1", "to": 1}))] {
        let mut s = session();
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        s.execute(cmd, params).unwrap();
        assert!(s.undo());
        s.execute("channel.target", json!({"channel": "green"})).unwrap();
        let picked = view(&s).target;
        assert!(s.redo());
        assert_eq!(view(&s).target, picked, "{cmd}");
    }
}

/// An alpha channel targeted and shown after the undo is still targeted and shown after redo
/// moves its index.
#[test]
fn redo_of_delete_or_move_follows_an_alpha_target_picked_after_undo() {
    for (cmd, params) in [("channel.delete", json!({"channel": "Alpha 1"})), ("channel.move", json!({"channel": "Alpha 1", "to": 1}))] {
        let mut s = session();
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        s.execute(cmd, params).unwrap();
        assert!(s.undo());
        s.execute("channel.target", json!({"channel": "Alpha 2"})).unwrap();
        assert!(s.redo());
        let st = s.active().unwrap();
        let ChannelTarget::Alpha(i) = st.channel_view.target else { panic!("{cmd}: an alpha channel stays targeted") };
        assert_eq!(st.doc.channels[i].name, "Alpha 2", "{cmd}");
        assert!(st.channel_view.alpha_shown(i), "{cmd}: its eye moves with it");
    }
}

/// A mask folded into a mode change by its `coalesce` key: the one step keeps the view the mode change kept for undo, and
/// redo makes both changes (#31478).
#[test]
fn a_mask_folded_into_a_mode_change_keeps_its_view_for_undo() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.execute("image.mode.cmyk", json!({"coalesce": "convert"})).unwrap();
    let states = s.active().unwrap().history.past_len();
    s.execute("layer.layerMask.revealAll", json!({"coalesce": "convert"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), states, "one step");
    crate::channel_cmds::target_layer_mask_on_redo(&mut s);
    for _ in 0..2 {
        assert!(s.undo());
        assert_eq!((doc(&s).mode, view(&s).target), (ColorMode::Rgb, ChannelTarget::Color(0)));
        assert!(s.redo());
        assert_eq!((doc(&s).mode, view(&s).target), (ColorMode::Cmyk, ChannelTarget::LayerMask));
    }
}

/// Redo of New Channel targets the new channel and shows it alone, as New Channel did, whatever was targeted before it
/// or picked after the undo (#29057).
#[test]
fn redo_of_new_channel_targets_it_alone_again() {
    for (earlier, picked) in [("composite", None), ("red", None), ("Alpha 1", None), ("red", Some("green"))] {
        let mut s = session();
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": earlier})).unwrap();
        s.execute("channel.new", json!({})).unwrap();
        let made = view(&s);
        assert_eq!(made.target, ChannelTarget::Alpha(1));
        for round in 0..2 {
            s.execute("edit.undo", json!({})).unwrap();
            assert_ne!(view(&s).target, made.target, "{earlier}, {round}");
            if let Some(channel) = picked {
                s.execute("channel.target", json!({"channel": channel})).unwrap();
            }
            s.execute("edit.redo", json!({})).unwrap();
            assert_eq!(view(&s), made, "{earlier}, {picked:?}, {round}");
            let st = s.active().unwrap();
            assert_eq!((st.channel_view.visible_colors(3), st.channel_view.alpha_shown(0), st.channel_view.alpha_shown(1)), (0, false, true));
        }
    }
}

/// [`Session::undo`] and [`Session::redo`] called directly also switch between the pixel and the alpha channel swatches
/// (#29057).
#[test]
fn a_direct_undo_or_redo_of_new_channel_switches_the_swatches() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let swatches = |s: &Session| [s.tools.foreground, s.tools.background];
    let pixel = swatches(&s);
    s.execute("channel.new", json!({})).unwrap();
    let alpha = swatches(&s);
    assert_ne!(alpha, pixel);
    assert!(s.undo());
    assert_eq!(swatches(&s), pixel);
    assert!(s.redo());
    assert_eq!(swatches(&s), alpha);
}
