//! #28411: in a Multichannel document with one channel the number keys follow the rows: Ctrl+3 (and Ctrl+2, as there
//! is no composite) the channel, Ctrl+4 the Quick Mask.

use serde_json::json;

use photocraft_engine::Session;
use photocraft_engine::channel_cmds::{ChannelTarget, ChannelView};

fn multichannel(mode: &str) -> Session {
    let mut session = photocraft_engine::session();
    session.execute("file.new", json!({"width": 24, "height": 12, "mode": mode})).unwrap();
    session.execute("image.mode.multichannel", json!({})).unwrap();
    session
}

/// Documents with one channel: an ink left of three, a converted Grayscale document and an alpha channel alone.
fn single_channel_documents() -> Vec<(&'static str, Session)> {
    let mut ink = multichannel("rgb");
    for _ in 0..2 {
        ink.execute("channel.delete", json!({"channel": 0})).unwrap();
    }
    let mut alpha = multichannel("grayscale");
    alpha.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    alpha.execute("channel.delete", json!({"channel": 0})).unwrap();
    let documents = vec![("ink", ink), ("gray", multichannel("grayscale")), ("alpha", alpha)];
    for (name, session) in &documents {
        let channels = &session.active().unwrap().doc.channels;
        assert_eq!(channels.len(), 1, "{name}");
        assert_eq!(channels[0].spot.is_none(), *name == "alpha", "{name}");
    }
    documents
}

fn view(session: &Session) -> &ChannelView {
    &session.active().unwrap().channel_view
}

fn eyes(session: &Session) -> (bool, bool) {
    (view(session).alpha_shown(0), !view(session).quick_mask_hidden)
}

fn press(session: &mut Session, digit: usize) {
    let command = if digit == 2 { "channel.target.composite".to_string() } else { format!("channel.target.slot{digit}") };
    session.execute(&command, json!({})).unwrap();
}

fn assert_no_channel_from(session: &mut Session, first: usize, name: &str) {
    let before = view(session).target;
    for slot in first..=11 {
        for command in [format!("channel.target.slot{slot}"), format!("channel.load.slot{slot}")] {
            assert!(!session.is_enabled(&command), "{name}: {command} has no row");
            assert!(session.execute(&command, json!({})).is_err(), "{name}: {command}");
        }
    }
    assert_eq!(view(session).target, before, "{name}");
}

#[test]
fn outside_quick_mask_the_keys_reach_only_the_channel() {
    for (name, mut session) in single_channel_documents() {
        for digit in [2, 3] {
            press(&mut session, digit);
            assert_eq!(view(&session).target, ChannelTarget::Alpha(0), "{name}: Ctrl+{digit}");
            assert!(view(&session).alpha_shown(0), "{name}: Ctrl+{digit}");
        }
        assert_no_channel_from(&mut session, 4, name);
    }
}

#[test]
fn in_quick_mask_the_keys_switch_between_the_channel_and_the_mask() {
    for (name, mut session) in single_channel_documents() {
        press(&mut session, 3);
        session.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        press(&mut session, 3);
        assert!((0..3).all(|k| view(&session).color_visible(k)), "{name}: the ink keeps its colour under the overlay");
        for (channel_eye, mask_eye) in [(true, true), (false, true), (true, false)] {
            session.execute("channel.setVisible", json!({"channel": 0, "visible": channel_eye})).unwrap();
            session.execute("channel.setVisible", json!({"channel": "quickMask", "visible": mask_eye})).unwrap();
            for (digit, target) in [(3, ChannelTarget::Alpha(0)), (4, ChannelTarget::Composite), (2, ChannelTarget::Alpha(0)), (4, ChannelTarget::Composite)] {
                press(&mut session, digit);
                assert_eq!(view(&session).target, target, "{name}: Ctrl+{digit}");
                assert_eq!(eyes(&session), (channel_eye, mask_eye), "{name}: Ctrl+{digit} leaves the eyes");
                assert!(session.active().unwrap().doc.quick_mask.is_some(), "{name}: Ctrl+{digit} stays in Quick Mask");
            }
        }
        assert_no_channel_from(&mut session, 5, name);
    }
}
