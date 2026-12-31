//! A new adjustment layer's mask takes the target over from an active alpha channel (#28270).

use serde_json::json;

use crate::Session;
use crate::channel_cmds::{ChannelTarget, ChannelView};

/// A document with one black channel of the kind `indicates` names, targeted.
fn channel_targeted(indicates: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    s
}

fn view(s: &Session) -> &ChannelView {
    &s.active().unwrap().channel_view
}

fn alpha_sample(s: &Session) -> f32 {
    s.active().unwrap().doc.channels[0].surface.sample_channel(8, 8, 0)
}

#[test]
fn the_new_mask_takes_the_edits_and_undo_gives_the_alpha_channel_back() {
    let mut s = channel_targeted("masked");
    let before = view(&s).clone();
    assert_eq!(before.target, ChannelTarget::Alpha(0));
    let alpha = alpha_sample(&s);
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    assert!(s.tools.mask_targeted, "the new mask sets the tools' mask target");
    for round in 0..2 {
        assert_eq!(view(&s).target, ChannelTarget::LayerMask, "{round}");
        assert!(view(&s).is_plain(&s.active().unwrap().doc), "{round}: the canvas shows the image alone");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(*view(&s), before, "{round}");
        s.execute("edit.redo", json!({})).unwrap();
    }
    s.execute("image.adjustments.invert", json!({})).unwrap();
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert!(mask.surface.sample_channel(8, 8, 0) < 0.9, "Invert changes the mask");
    assert_eq!(alpha_sample(&s), alpha, "and not the alpha channel");
}

/// A jump over the step in the History panel keeps the target, unlike Edit › Undo and Redo (#28048): the new mask is not in
/// the state before, so the composite is the target there, and it stays the target after.
#[test]
fn a_history_jump_over_the_step_moves_the_target_as_undo_and_redo_do() {
    let mut s = channel_targeted("masked");
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let past = s.active().unwrap().history.past_len();
    for round in 0..2 {
        for state in [past - 1, past] {
            s.execute("history.selectState", json!({"state": state})).unwrap();
            assert_eq!(view(&s).target, ChannelTarget::Composite, "{round}: at {state}");
            assert!(view(&s).is_plain(&s.active().unwrap().doc), "{round}: the canvas shows the image alone at {state}");
        }
    }
}

/// A jump that ends the target of the new mask also ends the tools' mask target, and a jump forward does not bring either back.
#[test]
fn a_history_jump_moves_the_tools_mask_flag_with_the_target() {
    let mut s = channel_targeted("masked");
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute("history.selectState", json!({"state": past - 1})).unwrap();
    assert!(!s.tools.mask_targeted, "back at the alpha channel");
    s.execute("history.selectState", json!({"state": past})).unwrap();
    assert!(!s.tools.mask_targeted, "forward, the composite is still the target");
}

/// A jump forward over a later layer without a mask drops the mask target there, as each Redo does.
#[test]
fn a_history_jump_checks_the_mask_target_at_each_state() {
    let mut s = channel_targeted("masked");
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let end = s.active().unwrap().history.past_len();
    s.execute("history.selectState", json!({"state": 0})).unwrap();
    for _ in 0..end {
        s.execute("edit.redo", json!({})).unwrap();
    }
    let stepwise = view(&s).target;
    assert_eq!(stepwise, ChannelTarget::Composite);
    s.execute("history.selectState", json!({"state": 0})).unwrap();
    s.execute("history.selectState", json!({"state": end})).unwrap();
    assert_eq!(view(&s).target, stepwise);
}

/// An alpha channel at index 0 with a spot channel after it, the alpha channel moved past the spot channel and targeted.
fn alpha_moved_past_spot() -> Session {
    let mut s = channel_targeted("masked");
    s.execute("channel.new", json!({"name": "Spot 1", "fill": "black"})).unwrap();
    s.execute("channel.options", json!({"channel": "Spot 1", "indicates": "spot"})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    s.execute("channel.move", json!({"channel": "Alpha 1", "to": 1})).unwrap();
    s
}

/// Go to history state `state` one step at a time, as Edit › Undo and Redo do.
fn step_to(s: &mut Session, state: usize) {
    loop {
        let past = s.active().unwrap().history.past_len();
        if past == state {
            return;
        }
        s.execute(if past > state { "edit.undo" } else { "edit.redo" }, json!({})).unwrap();
    }
}

/// A jump over a channel move and the adjustment layer after it targets the composite, as the mask targeted at the end is not
/// in the state before; the eyes stay with their channels.
#[test]
fn a_history_jump_replays_a_channel_move_before_the_new_mask() {
    let mut s = alpha_moved_past_spot();
    let start = s.active().unwrap().history.past_len() - 1;
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let end = s.active().unwrap().history.past_len();
    // Stepwise first, the jump after it from the same state.
    step_to(&mut s, start);
    step_to(&mut s, end);
    assert_eq!(view(&s).target, ChannelTarget::LayerMask);
    for (state, way) in [(start, "back"), (end, "forward")] {
        s.execute("history.selectState", json!({"state": state})).unwrap();
        assert_eq!(view(&s).target, ChannelTarget::Composite, "{way} over both steps");
        assert!(view(&s).is_plain(&s.active().unwrap().doc), "{way} over both steps");
    }
}

/// A jump to the Quick Mask row after the layer, from a state before it where the composite was picked, gives the
/// view stepwise Redo gives.
#[test]
fn a_history_jump_to_quick_mask_gives_the_view_redo_gives() {
    let mut s = channel_targeted("masked");
    let start = s.active().unwrap().history.past_len() - 1;
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let end = s.active().unwrap().history.past_len();
    step_to(&mut s, start);
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    step_to(&mut s, end);
    let redone = view(&s).clone();
    step_to(&mut s, start);
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("history.selectState", json!({"state": end})).unwrap();
    // The jump writes the alpha channel's eye as off where Redo leaves it out, which reads the same.
    assert!(!view(&s).alpha_shown(0));
    assert_eq!(ChannelView { alpha_visible: Vec::new(), ..view(&s).clone() }, redone);
    // Quick Mask takes the target off the adjustment layer's mask, so an edit goes to the Quick Mask.
    assert_eq!(view(&s).target, ChannelTarget::Composite);
}

/// A jump back and forward over Delete Channel keeps the target the deletion left, and does not shift it again.
#[test]
fn a_history_jump_back_and_forward_over_delete_channel_keeps_the_target() {
    let mut s = channel_targeted("masked");
    s.execute("channel.new", json!({"name": "Alpha 2", "fill": "black"})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 2"})).unwrap();
    let start = s.active().unwrap().history.past_len();
    s.execute("channel.delete", json!({"channel": "Alpha 1"})).unwrap();
    let end = s.active().unwrap().history.past_len();
    let deleted = view(&s).clone();
    assert_eq!(deleted.target, ChannelTarget::Alpha(0));
    s.execute("history.selectState", json!({"state": start})).unwrap();
    s.execute("history.selectState", json!({"state": end})).unwrap();
    assert_eq!(*view(&s), deleted);
}

/// A jump forward over a Multichannel document's Quick Mask session gives the view stepwise Redo gives: the ink
/// targeted before it is targeted after it.
#[test]
fn a_history_jump_over_a_multichannel_quick_mask_session_keeps_the_ink_targeted() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.new", json!({"name": "Saved"})).unwrap();
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    let start = s.active().unwrap().history.past_len();
    let ink = view(&s).target;
    assert!(matches!(ink, ChannelTarget::Alpha(_)));
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let end = s.active().unwrap().history.past_len();
    assert_eq!(view(&s).target, ink);
    step_to(&mut s, start);
    step_to(&mut s, end);
    let redone = view(&s).clone();
    step_to(&mut s, start);
    s.execute("history.selectState", json!({"state": end})).unwrap();
    assert_eq!(*view(&s), redone);
    assert_eq!(view(&s).target, ink);
}

/// A spot channel picked after the undo keeps its target and eye through the redo, as the step leaves a spot channel alone.
#[test]
fn a_redo_leaves_a_spot_channel_alone() {
    let mut s = channel_targeted("masked");
    s.execute("channel.new", json!({"name": "Spot 1", "fill": "black"})).unwrap();
    s.execute("channel.options", json!({"channel": "Spot 1", "indicates": "spot"})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "Spot 1"})).unwrap();
    let spot = view(&s).clone();
    assert_eq!(spot.target, ChannelTarget::Alpha(1));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(*view(&s), spot);
}

/// An alpha channel shown over the image stays on the canvas; an active path makes a vector mask, which is the target.
#[test]
fn an_alpha_overlay_stays_shown_and_a_vector_mask_is_targeted() {
    let mut s = channel_targeted("masked");
    s.execute("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [{"anchor": [2, 2]}, {"anchor": [12, 2]}, {"anchor": [12, 12]}]}]});
    s.execute("layer.newAdjustmentLayer.curves", json!({"path": path})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::VectorMask);
    assert!(view(&s).alpha_shown(0));
    // An eye switched off after the undo stays off through the redo.
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "red", "visible": false})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::VectorMask);
    assert!(!view(&s).color_visible(0) && !view(&s).alpha_shown(0));
}

/// Unchanged by #28270: Quick Mask, which stays on, and what is not measured: a colour channel, a spot channel, and a new fill layer.
#[test]
fn other_channels_and_fill_layers_keep_the_target() {
    let curves = "layer.newAdjustmentLayer.curves";
    for (indicates, channel, command) in [("masked", "red", curves), ("spot", "Alpha 1", curves), ("masked", "Alpha 1", "layer.newFillLayer.solidColor")] {
        let mut s = channel_targeted(indicates);
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        let before = view(&s).clone();
        s.execute(command, json!({})).unwrap();
        assert_eq!(*view(&s), before, "{indicates}, {channel}, {command}");
    }
    let mut s = channel_targeted("masked");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let before = view(&s).clone();
    s.execute(curves, json!({})).unwrap();
    assert_eq!(*view(&s), before, "Quick Mask");
}
