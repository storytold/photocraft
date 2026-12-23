//! A document holds 56 channels, colour channels and the Quick Mask included (#29077).

use super::*;
use photocraft_doc::MAX_CHANNELS;

/// A document in `mode` with every channel it can have.
fn full(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    while s.execute("channel.new", json!({})).is_ok() {
        assert!(alphas(&s) <= MAX_CHANNELS, "{mode}: no limit");
    }
    s
}

fn alphas(s: &Session) -> usize {
    s.active().unwrap().doc.channels.len()
}

/// `command` is refused with a message that names the limit, and changes nothing.
fn refused(s: &mut Session, command: &str, params: Value) {
    let before = s.active().unwrap().doc.clone();
    let error = s.execute(command, params).expect_err(command).to_string();
    assert!(error.contains(&MAX_CHANNELS.to_string()), "{command}: {error}");
    let after = &s.active().unwrap().doc;
    assert_eq!((after.channels.len(), after.mode, after.quick_mask.is_some()), (before.channels.len(), before.mode, before.quick_mask.is_some()), "{command}");
}

#[test]
fn every_command_that_adds_a_channel_stops_at_the_limit() {
    for (mode, colors) in [("rgb", 3), ("cmyk", 4), ("grayscale", 1)] {
        let mut s = full(mode);
        assert_eq!(alphas(&s) + colors, MAX_CHANNELS, "{mode}");
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        refused(&mut s, "channel.new", json!({}));
        refused(&mut s, "channel.newSpot", json!({}));
        refused(&mut s, "channel.duplicate", json!({"channel": 0}));
        refused(&mut s, "select.saveSelection", json!({}));
        refused(&mut s, "image.calculations", json!({}));
        refused(&mut s, "select.editInQuickMaskMode", json!({}));
        // An existing channel still takes the selection, and a deleted one makes room.
        s.execute("select.saveSelection", json!({"channel": 0, "operation": "replace"})).unwrap();
        s.execute("channel.delete", json!({"channel": 0})).unwrap();
        s.execute("select.saveSelection", json!({})).unwrap();
        assert_eq!(alphas(&s) + colors, MAX_CHANNELS, "{mode}");
    }
}

/// The limit is the destination's, and the active document stays active after the refusal.
#[test]
fn a_full_document_takes_no_channel_from_another() {
    let mut s = full("rgb");
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    for (command, params) in [("channel.duplicate", json!({"channel": 0, "document": 0})), ("select.saveSelection", json!({"document": 0}))] {
        refused(&mut s, command, params);
        assert_eq!((s.active_index(), s.documents()[0].doc.channels.len()), (Some(1), MAX_CHANNELS - 3), "{command}");
    }
}

#[test]
fn a_quick_mask_takes_the_room_of_a_channel() {
    let mut s = full("rgb");
    s.execute("channel.delete", json!({"channel": 0})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    refused(&mut s, "channel.new", json!({}));
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
}

/// A mode with more colour channels has no room for the channels of a full document; one with as
/// many or fewer does. A Multichannel document counts its inks once.
#[test]
fn a_mode_change_cannot_pass_the_limit() {
    let mut s = full("grayscale");
    refused(&mut s, "image.mode.rgb", json!({}));
    let mut s = full("rgb");
    refused(&mut s, "image.mode.cmyk", json!({}));
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS);
    refused(&mut s, "channel.new", json!({}));
    refused(&mut s, "image.mode.cmyk", json!({}));
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS - 3);
}
