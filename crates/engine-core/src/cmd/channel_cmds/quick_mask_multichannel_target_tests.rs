//! Leaving Quick Mask in a Multichannel document targets the ink channel targeted before it
//! (#19853).

use serde_json::json;

use super::ChannelTarget;
use crate::Session;
use crate::channel_cmds::ChannelView;

fn multichannel() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn quick_mask_round_trip(s: &mut Session) {
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
}

#[test]
fn a_targeted_ink_is_targeted_again_after_quick_mask() {
    for ink in ["Cyan", "Magenta", "Yellow"] {
        let mut s = multichannel();
        s.execute("channel.target", json!({"channel": ink})).unwrap();
        let before = view(&s);
        assert!(matches!(before.target, ChannelTarget::Alpha(_)), "{ink} is an ink row");
        quick_mask_round_trip(&mut s);
        let after = view(&s);
        assert_eq!(after.target, before.target, "{ink}");
        assert_eq!(after.alpha_visible, before.alpha_visible, "{ink}: eyes unchanged");
    }
}

#[test]
fn an_ink_with_its_eye_off_keeps_the_others_eyes_and_the_target() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Yellow"})).unwrap();
    for (ink, on) in [("Cyan", true), ("Magenta", false), ("Yellow", true)] {
        s.execute("channel.setVisible", json!({"channel": ink, "visible": on})).unwrap();
    }
    let before = view(&s);
    quick_mask_round_trip(&mut s);
    let after = view(&s);
    assert_eq!((after.target, &after.alpha_visible), (before.target, &before.alpha_visible));
}

#[test]
fn undoing_the_exit_targets_the_quick_mask_again() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    let ink = view(&s).target;
    quick_mask_round_trip(&mut s);
    assert!(s.undo());
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    assert_eq!(view(&s).target, ChannelTarget::Composite, "painting goes to the Quick Mask");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, ink);
}

#[test]
fn retargeting_the_composite_in_quick_mask_keeps_quick_mask_active_and_restores_saved_ink() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    let saved_ink = view(&s).target;
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    assert_eq!(view(&s).target, ChannelTarget::Composite);
    assert!(!view(&s).all_inks, "Quick Mask targeting never promotes to all inks");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, saved_ink, "exit restores the ink saved on entry");
}

#[test]
fn retargeting_composite_in_quick_mask_restores_single_ink_eye_state() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    let before = view(&s);
    assert_eq!(before.alpha_visible, [false, true, false]);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Cyan", "visible": true})).unwrap();
    let edited_eyes = view(&s).alpha_visible;
    assert_eq!(edited_eyes, [true, true, false]);
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::Composite);
    assert_eq!(view(&s).alpha_visible, edited_eyes);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, before.target);
    assert!(!view(&s).all_inks);
    assert_eq!(view(&s).alpha_visible, edited_eyes);
}

#[test]
fn retargeting_composite_in_quick_mask_restores_all_ink_eye_state() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let before = view(&s);
    assert!(before.all_inks);
    assert_eq!(before.alpha_visible, [true; 3]);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::Composite);
    assert!(!view(&s).all_inks);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, before.target);
    assert!(view(&s).all_inks);
    assert_eq!(view(&s).alpha_visible, before.alpha_visible);
}

#[test]
fn a_single_gray_ink_keeps_its_visibility_when_it_is_targeted_in_quick_mask() {
    for visible in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 4, "mode": "grayscale"})).unwrap();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.channels.len(), 1, "Grayscale converts to one ink");
        s.execute("channel.target.composite", json!({})).unwrap();
        assert_eq!(view(&s).target, ChannelTarget::Alpha(0), "the only ink stands in for the composite");
        assert!(!view(&s).all_inks);
        assert_eq!(view(&s).alpha_visible, [true]);

        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert_eq!(view(&s).before_quick_mask, Some(ChannelTarget::Alpha(0)));
        s.execute("channel.setVisible", json!({"channel": "Black", "visible": visible})).unwrap();
        s.execute("channel.target.composite", json!({})).unwrap();
        assert!(s.active().unwrap().doc.quick_mask.is_some());
        assert_eq!(view(&s).target, ChannelTarget::Alpha(0));
        assert_eq!(view(&s).alpha_visible, [visible]);

        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        assert_eq!(view(&s).target, ChannelTarget::Alpha(0));
        assert_eq!(view(&s).alpha_visible, [true], "the only channel's eye is on after Quick Mask (#28415)");
    }
}

#[test]
fn composite_shortcut_restores_composite_without_a_composite_row() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    let view = view(&s);
    assert!(view.all_inks);
    assert_eq!(view.alpha_visible, [true; 3]);
}

#[test]
fn an_rgb_document_still_targets_the_composite_after_quick_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_ne!(view(&s).target, ChannelTarget::Composite);
    quick_mask_round_trip(&mut s);
    assert_eq!(view(&s).target, ChannelTarget::Composite);
}

fn targeted_name(s: &Session) -> Option<String> {
    let st = s.active().unwrap();
    match st.channel_view.target {
        ChannelTarget::Alpha(i) => Some(st.doc.channels[i].name.clone()),
        _ => None,
    }
}

#[test]
fn deleting_or_moving_inks_in_quick_mask_keeps_the_saved_ink() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(targeted_name(&s).as_deref(), Some("Magenta"), "after a delete");

    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.move", json!({"channel": "Cyan", "to": 2})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(targeted_name(&s).as_deref(), Some("Cyan"), "after a move");
}

#[test]
fn deleting_the_saved_ink_in_quick_mask_targets_an_ink_that_is_left() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.delete", json!({"channel": "Magenta"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(matches!(targeted_name(&s).as_deref(), Some("Cyan" | "Yellow")));
}

#[test]
fn undoing_the_enter_targets_the_ink_again() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    let ink = view(&s).target;
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.undo());
    assert!(s.active().unwrap().doc.quick_mask.is_none());
    assert_eq!(view(&s).target, ink);
    assert_eq!(view(&s).before_quick_mask, None);
}

#[test]
fn undoing_or_redoing_a_delete_or_move_in_quick_mask_keeps_the_saved_ink() {
    for (cmd, params) in [("channel.delete", json!({"channel": "Cyan"})), ("channel.move", json!({"channel": "Magenta", "to": 2}))] {
        for redo in [false, true] {
            let mut s = multichannel();
            s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            s.execute(cmd, params.clone()).unwrap();
            assert!(s.undo());
            if redo {
                assert!(s.redo());
            }
            s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
            assert_eq!(targeted_name(&s).as_deref(), Some("Magenta"), "{cmd}, redo: {redo}");
        }
    }
}

#[test]
fn redoing_the_exit_targets_the_ink_again() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    let ink = view(&s).target;
    quick_mask_round_trip(&mut s);
    assert!(s.undo());
    assert!(s.redo());
    assert!(s.active().unwrap().doc.quick_mask.is_none());
    assert_eq!(view(&s).target, ink);
}

/// Redo of Enter Quick Mask saves the ink targeted after the undo and keeps the eyes set then
/// (#20748).
#[test]
fn redoing_the_enter_keeps_the_target_and_eyes_picked_after_undo() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "Yellow"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Magenta", "visible": false})).unwrap();
    let picked = view(&s);
    assert!(s.redo());
    assert_eq!(view(&s).target, ChannelTarget::Composite, "painting goes to the Quick Mask");
    assert_eq!(view(&s).alpha_visible, picked.alpha_visible, "eyes kept");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, picked.target, "the ink picked after the undo");
}

/// Quick Mask entered from the composite, undone, an ink targeted, then redone: painting goes to
/// the Quick Mask, not the ink, and leaving targets the ink again.
#[test]
fn redoing_an_enter_from_the_composite_saves_the_ink_picked_after_undo() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(view(&s).all_inks, "Multichannel composite is all inks");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "Yellow"})).unwrap();
    let ink = view(&s).target;
    assert!(s.redo());
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    assert_eq!(view(&s).target, ChannelTarget::Composite, "painting goes to the Quick Mask");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, ink, "the ink picked after the undo");
}

/// Quick Mask entered and left from the composite, both undone, an ink targeted, both redone:
/// the redone exit targets the ink the redone entry saved.
#[test]
fn redoing_an_exit_from_the_composite_targets_the_ink_picked_after_undo() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(view(&s).all_inks, "Multichannel composite is all inks");
    quick_mask_round_trip(&mut s);
    assert!(s.undo());
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "Yellow"})).unwrap();
    let ink = view(&s).target;
    assert!(s.redo());
    assert!(s.redo());
    assert!(s.active().unwrap().doc.quick_mask.is_none());
    assert_eq!(view(&s).target, ink, "the ink picked after the undo");
}

#[test]
fn leaving_multichannel_in_quick_mask_exits_to_the_composite() {
    let mut s = multichannel();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(s.active().unwrap().doc.quick_mask.is_some(), "the conversion keeps Quick Mask on");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(targeted_name(&s), None, "no alpha channel the user never picked");

    let mut rgb = crate::session();
    rgb.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
    rgb.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    quick_mask_round_trip(&mut rgb);
    assert_eq!(view(&s).target, view(&rgb).target, "the target RGB leaves Quick Mask with");
}

#[test]
fn undoing_an_exit_after_leaving_multichannel_keeps_the_saved_ink() {
    let mut s = multichannel();
    s.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    let ink = view(&s).target;
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(view(&s).target, ChannelTarget::Composite);

    assert!(s.undo());
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    assert_eq!((view(&s).target, view(&s).before_quick_mask), (ChannelTarget::Composite, Some(ink)), "after undo");
    assert!(s.redo());
    assert!(s.active().unwrap().doc.quick_mask.is_none());
    assert_eq!((view(&s).target, view(&s).before_quick_mask), (ChannelTarget::Composite, None), "after redo");

    assert!(s.undo());
    assert!(s.undo(), "undo the conversion");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(targeted_name(&s).as_deref(), Some("Cyan"));
}

#[test]
fn a_targeted_regular_alpha_is_targeted_again_after_quick_mask() {
    let mut s = multichannel();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let before = view(&s).target;
    assert!(matches!(before, ChannelTarget::Alpha(_)));
    quick_mask_round_trip(&mut s);
    assert_eq!(targeted_name(&s).as_deref(), Some("Alpha 1"));
    assert_eq!(view(&s).target, before);
}
