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
    refused(&mut s, "image.mode.indexedColor", json!({}));
    let mut s = full("rgb");
    refused(&mut s, "image.mode.cmyk", json!({}));
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS);
    refused(&mut s, "channel.new", json!({}));
    refused(&mut s, "image.mode.cmyk", json!({}));
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS - 3);
}

/// A document opened with more channels than the limit still changes to a mode that needs no more.
#[test]
fn a_document_over_the_limit_changes_mode_when_it_does_not_grow() {
    let mut s = full("rgb");
    s.edit("Open with too many channels", |doc, _| {
        let extra = doc.channels[0].clone();
        doc.channels.push(extra);
        Ok(())
    })
    .unwrap();
    refused(&mut s, "image.mode.cmyk", json!({}));
    s.execute("image.mode.lab", json!({})).unwrap();
    // The new channel is active, and Grayscale would keep only that one (#29064).
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS - 2);
}

#[test]
fn merge_channels_stops_at_the_limit() {
    let mut s = crate::session();
    for _ in 0..=MAX_CHANNELS {
        s.execute("file.new", json!({"width": 1, "height": 1, "mode": "grayscale"})).unwrap();
    }
    let documents: Vec<usize> = (0..=MAX_CHANNELS).collect();
    refused(&mut s, "channel.merge", json!({"documents": documents}));
    s.execute("channel.merge", json!({"documents": documents[1..]})).unwrap();
    assert_eq!(alphas(&s), MAX_CHANNELS - 3);
}

/// Convert to Profile counts as Image › Mode does, but a Multichannel document's inks stay as
/// spot channels beside the new mode's colours.
#[test]
fn a_profile_conversion_cannot_pass_the_limit() {
    let mut s = full("rgb");
    refused(&mut s, "edit.convertToProfile", json!({"profile": "coated-cmyk"}));
    refused(&mut s, "edit.convertToProfile", json!({"profile": "coated-cmyk", "dither": true}));
    s.execute("edit.convertToProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    refused(&mut s, "edit.convertToProfile", json!({"profile": "srgb"}));
    refused(&mut s, "color.profileMismatch", json!({"action": "convert"}));
}

/// A command refused for the limit leaves a floating selection floating, without a History step.
#[test]
fn a_refusal_at_the_limit_leaves_the_piece_floating() {
    fn float(s: &mut Session) {
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    }
    fn stays(s: &mut Session, command: &str, params: Value) {
        let steps = s.active().unwrap().history.past_len();
        refused(s, command, params);
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{command}: the piece still floats");
        assert_eq!(st.history.past_len(), steps, "{command}: no History step");
    }
    let mut s = full("rgb");
    float(&mut s);
    stays(&mut s, "channel.duplicate", json!({"channel": 0}));
    stays(&mut s, "select.saveSelection", json!({}));
    stays(&mut s, "select.saveSelection", json!({"channel": 0, "operation": "new"}));
    stays(&mut s, "image.calculations", json!({}));
    stays(&mut s, "select.editInQuickMaskMode", json!({}));
    stays(&mut s, "image.mode.cmyk", json!({}));
    stays(&mut s, "edit.convertToProfile", json!({"profile": "coated-cmyk"}));

    // What needs no new channel still runs, and drops the piece.
    for (command, params) in [
        ("select.saveSelection", json!({"channel": 0, "operation": "replace"})),
        ("image.calculations", json!({"result": "selection"})),
        ("channel.duplicate", json!({"channel": 0, "document": "new"})),
        ("image.mode.lab", json!({})),
    ] {
        let mut s = full("rgb");
        float(&mut s);
        s.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert!(crate::float_cmds::floating(&s.documents()[0]).is_none(), "{command}");
    }

    // A Duotone's two inks need one channel more than its gray.
    let mut s = full("grayscale");
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    float(&mut s);
    stays(&mut s, "image.mode.multichannel", json!({}));
}

/// A Multichannel merge without `documents` takes every matching document, so the check before
/// dispatch counts those, not zero (review on #34304).
#[test]
fn a_multichannel_merge_without_documents_is_counted_before_dispatch() {
    let mut s = crate::session();
    for _ in 0..=MAX_CHANNELS {
        s.execute("file.new", json!({"width": 1, "height": 1, "mode": "grayscale"})).unwrap();
    }
    let err = super::admit_command(&s, "channel.merge", &json!({"mode": "multichannel"})).expect_err("over the limit").to_string();
    assert!(err.contains(&MAX_CHANNELS.to_string()), "{err}");
    assert!(super::admit_command(&s, "channel.merge", &json!({})).is_ok(), "RGB takes three of them");
}
