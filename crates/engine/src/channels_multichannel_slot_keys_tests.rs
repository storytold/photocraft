use serde_json::json;

use photocraft_engine::Session;
use photocraft_engine::channel_cmds::ChannelTarget;

fn document(mode: &str) -> Session {
    let mut session = photocraft_engine::session();
    session.execute("file.new", json!({"width": 24, "height": 12, "mode": mode})).unwrap();
    session
}

fn press_slot(session: &mut Session, slot: usize, target: ChannelTarget) {
    let command = format!("channel.target.slot{slot}");
    assert!(session.is_enabled(&command), "{command} should have a row");
    session.execute(&command, json!({})).unwrap();
    assert_eq!(session.active().unwrap().channel_view.target, target, "{command}");
}

fn assert_missing_slot(session: &mut Session, command: &str) {
    let old_target = session.active().unwrap().channel_view.target;
    assert!(!session.is_enabled(command), "{command} has no displayed row");
    assert!(session.execute(command, json!({})).is_err());
    assert_eq!(session.active().unwrap().channel_view.target, old_target);
}

#[test]
fn multichannel_slots_pick_visible_inks_then_saved_alpha() {
    for (mode, inks) in [("rgb", 3), ("cmyk", 4)] {
        let mut session = document(mode);
        session.execute("image.mode.multichannel", json!({})).unwrap();
        assert_eq!(session.active().unwrap().doc.channels.len(), inks);
        for ink in 0..inks {
            press_slot(&mut session, 3 + ink, ChannelTarget::Alpha(ink));
        }
        // The existing composite command restores all inks without adding a numbered ink slot.
        assert!(session.is_enabled("channel.target.composite"));
        session.execute("channel.target.composite", json!({})).unwrap();
        let view = &session.active().unwrap().channel_view;
        assert_eq!(view.target, ChannelTarget::Alpha(0));
        assert!(view.all_inks);
        assert_eq!(view.alpha_visible, vec![true; inks]);
        assert_missing_slot(&mut session, &format!("channel.target.slot{}", 3 + inks));

        session.execute("channel.new", json!({"name": "Saved alpha"})).unwrap();
        press_slot(&mut session, 3, ChannelTarget::Alpha(0));
        press_slot(&mut session, 3 + inks, ChannelTarget::Alpha(inks));
        assert_missing_slot(&mut session, &format!("channel.target.slot{}", 4 + inks));
    }
}

#[test]
fn quick_mask_takes_the_slot_after_the_last_saved_channel() {
    for (mode, extra, last_saved) in [("rgb", false, 5), ("rgb", true, 6), ("cmyk", false, 6)] {
        let mut session = document(mode);
        session.execute("image.mode.multichannel", json!({})).unwrap();
        if extra {
            session.execute("channel.new", json!({"name": "Saved alpha"})).unwrap();
        }
        let mask_slot = last_saved + 1;
        let mask_command = format!("channel.target.slot{mask_slot}");
        assert_missing_slot(&mut session, &mask_command);
        session.execute("select.editInQuickMaskMode", json!({})).unwrap();
        press_slot(&mut session, last_saved, ChannelTarget::Alpha(last_saved - 3));
        assert!(session.active().unwrap().doc.quick_mask.is_some());
        press_slot(&mut session, mask_slot, ChannelTarget::Composite);
        assert!(session.active().unwrap().doc.quick_mask.is_some());
        assert_missing_slot(&mut session, &format!("channel.target.slot{}", mask_slot + 1));
        session.execute("select.editInQuickMaskMode", json!({})).unwrap();
        assert_missing_slot(&mut session, &mask_command);
    }
}

#[test]
fn other_modes_and_single_channel_multichannel_keep_their_slots() {
    for (mode, components) in [("rgb", 3), ("cmyk", 4), ("lab", 3), ("grayscale", 0)] {
        let mut session = document(mode);
        session.execute("channel.new", json!({})).unwrap();
        if components > 0 {
            press_slot(&mut session, 3, ChannelTarget::Color(0));
        }
        press_slot(&mut session, 3 + components, ChannelTarget::Alpha(0));
        session.execute("channel.target.composite", json!({})).unwrap();
        assert_eq!(session.active().unwrap().channel_view.target, ChannelTarget::Composite);
    }

    let mut session = document("grayscale");
    session.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.channels.len(), 1);
    press_slot(&mut session, 3, ChannelTarget::Color(0));
    press_slot(&mut session, 6, ChannelTarget::Alpha(0));
    session.execute("channel.target.composite", json!({})).unwrap();
    let view = &session.active().unwrap().channel_view;
    assert_eq!(view.target, ChannelTarget::Composite);
    assert!(!view.all_inks);
    assert_eq!(view.alpha_visible, [true]);
}
