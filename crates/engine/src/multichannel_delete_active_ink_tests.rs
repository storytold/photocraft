//! Deleting the active channel of a Multichannel document, which has no composite to fall back to,
//! makes a channel that is left active (#28413).

use serde_json::json;

use photocraft_engine::Session;
use photocraft_engine::channel_cmds::ChannelTarget;

fn document(mode: &str) -> Session {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": mode})).unwrap();
    s
}

fn multichannel() -> Session {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn target(s: &mut Session, channel: &str) {
    s.execute("channel.target", json!({"channel": channel})).unwrap();
}

/// Deletes the active channel, as the panel's trash does.
fn delete_active(s: &mut Session) {
    s.execute("channel.delete", json!({})).unwrap();
}

/// The name of the active channel and whether its eye is on; `None` for the composite.
fn active(s: &Session) -> Option<(String, bool)> {
    let st = s.active().unwrap();
    match st.channel_view.target {
        ChannelTarget::Alpha(i) => Some((st.doc.channels[i].name.clone(), st.channel_view.alpha_shown(i))),
        _ => None,
    }
}

#[test]
fn the_last_ink_left_is_active_and_shown() {
    let inks = ["Cyan", "Magenta", "Yellow"];
    for left in inks {
        let mut s = multichannel();
        for ink in inks.into_iter().filter(|ink| *ink != left) {
            target(&mut s, ink);
            delete_active(&mut s);
        }
        assert_eq!(active(&s), Some((left.to_string(), true)));
        assert!(!s.active().unwrap().channel_view.all_inks, "{left}: one channel is active, not all of several");
    }
}

/// With every ink active, as right after the conversion, the last one left is a single target
/// again, not every ink of several.
#[test]
fn the_last_of_every_active_ink_is_a_single_target() {
    let mut s = multichannel();
    s.execute("channel.target.composite", json!({})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan"})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "both inks left are still active");
    s.execute("channel.delete", json!({"channel": "Magenta"})).unwrap();
    assert!(!s.active().unwrap().channel_view.all_inks);
    assert_eq!(active(&s), Some(("Yellow".to_string(), true)));
}

/// An alpha channel beside the last ink isn't one more ink: the ink is a single target all the
/// same, which the trash deletes.
#[test]
fn the_last_ink_beside_an_alpha_channel_is_a_single_target() {
    let mut s = multichannel();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    s.execute("channel.target.composite", json!({})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan"})).unwrap();
    assert!(s.active().unwrap().channel_view.all_inks, "both inks left are still active");
    s.execute("channel.delete", json!({"channel": "Magenta"})).unwrap();
    assert!(!s.active().unwrap().channel_view.all_inks);
    assert_eq!(active(&s), Some(("Yellow".to_string(), true)));
    delete_active(&mut s);
    assert_eq!(active(&s), Some(("Alpha 1".to_string(), true)));
}

#[test]
fn undo_and_redo_follow_the_deleted_ink() {
    let mut s = multichannel();
    target(&mut s, "Yellow");
    delete_active(&mut s);
    let after = active(&s);
    assert!(after.is_some());
    assert!(s.undo());
    assert_eq!(active(&s), Some(("Yellow".to_string(), true)));
    assert!(s.redo());
    assert_eq!(active(&s), after);
}

#[test]
fn an_ink_is_preferred_to_an_alpha_channel() {
    let mut s = multichannel();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    for ink in ["Yellow", "Magenta"] {
        target(&mut s, ink);
        delete_active(&mut s);
        assert_ne!(active(&s).unwrap().0, "Alpha 1", "after {ink}");
    }
    target(&mut s, "Cyan");
    delete_active(&mut s);
    assert_eq!(active(&s), Some(("Alpha 1".to_string(), true)), "the only channel left");
}

#[test]
fn leaving_quick_mask_targets_an_ink_that_is_left() {
    let mut s = multichannel();
    target(&mut s, "Magenta");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.delete", json!({"channel": "Magenta"})).unwrap();
    assert!(s.active().unwrap().doc.quick_mask.is_some(), "still in Quick Mask");
    assert_eq!(active(&s), None, "painting goes to the Quick Mask");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert!(active(&s).is_some_and(|(_, shown)| shown));
}

#[test]
fn other_modes_go_back_to_the_composite() {
    for mode in ["rgb", "cmyk", "lab", "grayscale"] {
        let mut s = document(mode);
        for name in ["Alpha 1", "Alpha 2"] {
            s.execute("channel.new", json!({"name": name, "fill": "black"})).unwrap();
        }
        target(&mut s, "Alpha 1");
        delete_active(&mut s);
        assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite, "{mode}");
    }
}
