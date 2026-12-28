//! A channel duplicated inside its document becomes the active channel, with every eye as it was (#27478).

use serde_json::json;

use super::ChannelTarget;
use crate::Session;
use crate::channel_cmds::ChannelView;

/// An RGB document with a masked layer active, a spot channel "Ink" and an alpha channel "Saved", in that order.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
    s.execute("channel.new", json!({"name": "Saved"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

/// The eyes: the colour channels, then the alpha and spot channels.
fn eyes(s: &Session) -> Vec<bool> {
    let st = s.active().unwrap();
    (0..3).map(|k| st.channel_view.color_visible(k)).chain((0..st.doc.channels.len()).map(|i| st.channel_view.alpha_shown(i))).collect()
}

#[test]
fn the_copy_is_the_only_active_channel_and_no_eye_changes() {
    for source in [json!("Saved"), json!("Ink"), json!({"color": 1}), json!("mask")] {
        let mut s = session();
        s.execute("channel.target", json!({"channel": source})).unwrap();
        let before = eyes(&s);
        let made = s.execute("channel.duplicate", json!({"channel": source})).unwrap();
        assert_eq!(made["channel"], json!(2), "{source}: the copy is the last channel");
        let after = view(&s);
        assert_eq!((after.target, after.selected_colors.len(), after.all_inks), (ChannelTarget::Alpha(2), 0, false), "{source}");
        assert_eq!(eyes(&s), [before, vec![false]].concat(), "{source}: the copy's eye is off, the others stay");
    }
}

#[test]
fn duplicating_a_channel_preserves_all_eyes_hidden_during_a_transform() {
    let mut s = session();
    s.execute("channel.target", json!({"channel":"Saved"})).unwrap();
    let st = s.active_mut().unwrap();
    st.channel_transform = Some(crate::channel_transform::Guard { layer: st.active_layer, target: json!({"channel":1}), live_mask: false });
    s.execute("channel.setVisible", json!({"channel":"Saved","visible":false})).unwrap();
    s.active_mut().unwrap().channel_transform = None;
    assert!(eyes(&s).iter().all(|on| !on));
    s.execute("channel.duplicate", json!({"channel":"Saved"})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::Alpha(2));
    assert!(eyes(&s).iter().all(|on| !on));
}

#[test]
fn delete_channel_straight_after_removes_the_copy() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    s.execute("channel.duplicate", json!({"channel": "Saved"})).unwrap();
    assert_eq!(names(&s), ["Ink", "Saved", "Saved copy"]);
    s.execute("channel.delete", json!({})).unwrap();
    assert_eq!(names(&s), ["Ink", "Saved"]);
}

#[test]
fn an_edit_after_duplicating_a_layer_mask_leaves_the_mask_alone() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    s.execute("channel.duplicate", json!({"channel": "mask"})).unwrap();
    s.execute("image.adjustments.invert", json!({})).unwrap();
    let st = s.active().unwrap();
    let mask = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
    assert_eq!((mask.sample_channel(4, 4, 0), st.doc.channels[2].surface.sample_channel(4, 4, 0)), (1.0, 0.0), "the copy turned black");
}

#[test]
fn a_duplicated_quick_mask_stays_active() {
    let target_and_eyes = |s: &Session| {
        let v = view(s);
        (v.target, v.color_hidden, v.alpha_visible, v.quick_mask_hidden)
    };
    let mut s = session();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    let before = target_and_eyes(&s);
    s.execute("channel.duplicate", json!({"channel": "quickMask"})).unwrap();
    assert_eq!((names(&s).len(), target_and_eyes(&s)), (3, before));
}

#[test]
fn one_undo_removes_the_copy_and_brings_the_earlier_channel_back() {
    // Duplicating a row that is not the active one: undo returns to the active one.
    for active in [json!("Saved"), json!({"color": 0}), json!("mask"), json!("composite")] {
        let mut s = session();
        s.execute("channel.target", json!({"channel": active})).unwrap();
        let (before, steps) = (view(&s), s.active().unwrap().history.past_len());
        s.execute("channel.duplicate", json!({"channel": "Ink"})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{active}: one history state");
        assert!(s.undo());
        assert_eq!(names(&s), ["Ink", "Saved"], "{active}");
        assert_eq!((view(&s).target, view(&s).selected_colors), (before.target, before.selected_colors), "{active}");
        // Redo leaves the target alone, as redo of New Channel does.
        assert!(s.redo());
        assert_eq!((names(&s).len(), view(&s).target), (3, before.target), "{active}, redone");
    }
}

#[test]
fn undo_after_copying_with_the_layer_mask_targeted_targets_the_mask_for_the_tools_again() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.tools.mask_targeted);
    s.execute("channel.duplicate", json!({"channel": "Saved"})).unwrap();
    assert!(!s.tools.mask_targeted, "the copy is what is painted on");
    assert!(s.undo());
    assert_eq!(view(&s).target, ChannelTarget::LayerMask);
    assert!(s.tools.mask_targeted, "the tools follow the restored mask target");
}

/// The app gives up its own mask target by this flag when Quick Mask takes over, also when the entry is redone.
#[test]
fn redo_into_quick_mask_leaves_the_tools_mask_flag_as_entering_does() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::Composite, true));
    assert!(s.undo());
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::LayerMask, true));
    assert!(s.redo());
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::Composite, true));
}

/// With Quick Mask on, a step that brings the layer mask or a saved channel back as the target still tells the tools.
#[test]
fn undo_and_redo_within_quick_mask_tell_the_tools_which_mask_is_the_target() {
    let mut s = session();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.tools.mask_targeted);
    s.execute("channel.duplicate", json!({"channel": "Saved"})).unwrap();
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::Alpha(2), false), "the copy is painted on");
    assert!(s.undo());
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::LayerMask, true));
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    s.execute("channel.duplicate", json!({"channel": "Saved"})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.undo());
    assert_eq!((view(&s).target, s.tools.mask_targeted), (ChannelTarget::Alpha(1), false));
}

#[test]
fn two_copies_with_one_coalesce_key_are_one_state_and_undo_brings_the_earlier_channel_back() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    let (before, steps) = (view(&s), s.active().unwrap().history.past_len());
    for _ in 0..2 {
        s.execute("channel.duplicate", json!({"channel": "Saved", "coalesce": "dup"})).unwrap();
    }
    assert_eq!((names(&s).len(), s.active().unwrap().history.past_len()), (4, steps + 1));
    assert_eq!(view(&s).target, ChannelTarget::Alpha(3));
    assert!(s.undo());
    assert_eq!(names(&s), ["Ink", "Saved"]);
    assert_eq!(view(&s).target, before.target, "the channel active before the first copy");
}

/// Two moves that share one state: redo makes both changes to the view, not only the first.
#[test]
fn redo_of_a_joined_state_keeps_the_target_on_its_channel() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    for to in [1, 0] {
        s.execute("channel.move", json!({"channel": "Ink", "to": to, "coalesce": "order"})).unwrap();
    }
    assert_eq!((names(&s), s.active().unwrap().history.past_len()), (vec!["Ink".to_owned(), "Saved".to_owned()], steps + 1));
    assert!(s.undo() && s.redo());
    assert_eq!(view(&s).target, ChannelTarget::Alpha(1), "Saved is still the active channel");
}

/// Copying into another document changes what is active in neither.
#[test]
fn a_copy_in_another_document_is_not_made_active() {
    let mut s = session();
    s.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    assert!(s.set_active(0));
    s.execute("channel.target", json!({"channel": "Saved"})).unwrap();
    let before = view(&s);
    s.execute("channel.duplicate", json!({"channel": "Saved", "document": 1})).unwrap();
    assert_eq!((s.active_index(), view(&s)), (Some(0), before));
    assert_eq!(s.documents()[1].channel_view.target, ChannelTarget::Composite);
    assert_eq!(s.documents()[1].doc.channels.len(), 1);
}
