//! In Quick Mask, targeting an alpha channel shows that channel alone, and the Quick Mask eye comes
//! back on when the channel stops being the target (#28367).

use serde_json::{Value, json};

use super::ChannelTarget;
use crate::Session;

const QUICK_MASK_ROW: [&str; 4] = ["Red", "Green", "Blue", "Quick Mask"];

/// Quick Mask on, over an RGB document with the alpha channels "Alpha 1" and "Alpha 2" and the spot
/// channel "Ink".
fn quick_mask() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 2"})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.rect", json!({"x": 5, "y": 2, "width": 10, "height": 5})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s
}

fn click(s: &mut Session, channel: impl Into<Value>) {
    let channel: Value = channel.into();
    s.execute("channel.target", json!({"channel": channel})).unwrap();
}

/// The Quick Mask eye as `document.inspect` reports it; panics when the document has left Quick Mask.
fn quick_eye(s: &Session) -> bool {
    super::channels_json(s.active().unwrap())["quickMask"]["visible"].as_bool().expect("still in Quick Mask")
}

/// The rows with their eye on.
fn shown(s: &Session) -> Vec<String> {
    let st = s.active().unwrap();
    let mut rows: Vec<String> =
        ["Red", "Green", "Blue"].iter().enumerate().filter(|(k, _)| st.channel_view.color_visible(*k)).map(|(_, n)| (*n).into()).collect();
    rows.extend(st.doc.channels.iter().enumerate().filter(|(i, _)| st.channel_view.alpha_shown(*i)).map(|(_, c)| c.name.clone()));
    if quick_eye(s) {
        rows.push("Quick Mask".into());
    }
    rows
}

fn mask(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    doc.quick_mask.as_ref().unwrap().surface.read_region(doc.bounds())
}

fn target(s: &Session) -> ChannelTarget {
    s.active().unwrap().channel_view.target
}

#[test]
fn an_alpha_channel_is_shown_alone_and_the_quick_mask_row_shows_the_mask_again() {
    let mut s = quick_mask();
    let before = mask(&s);
    click(&mut s, "Alpha 1");
    assert_eq!(shown(&s), ["Alpha 1"]);
    click(&mut s, "Alpha 2");
    assert_eq!(shown(&s), ["Alpha 2"], "from one alpha channel to the next");
    click(&mut s, "composite");
    assert_eq!(shown(&s), QUICK_MASK_ROW);
    assert_eq!(mask(&s), before);
}

#[test]
fn deleting_the_shown_channel_brings_every_eye_back() {
    let mut s = quick_mask();
    let before = mask(&s);
    click(&mut s, "Alpha 1");
    s.execute("channel.delete", json!({"channel": "Alpha 2"})).unwrap();
    assert_eq!(shown(&s), ["Alpha 1"], "another channel deleted");
    s.execute("channel.delete", json!({"channel": "Alpha 1"})).unwrap();
    assert_eq!(target(&s), ChannelTarget::Composite, "the Quick Mask row is active");
    assert_eq!(shown(&s), QUICK_MASK_ROW);
    assert_eq!(mask(&s), before);
    assert!(s.undo());
    assert_eq!(shown(&s), ["Alpha 1"], "undo shows the channel alone again");
    assert!(s.redo());
    assert_eq!(shown(&s), QUICK_MASK_ROW);
}

/// Undo can take the shown channel away without Delete Channel.
#[test]
fn undoing_the_step_that_made_the_shown_channel_brings_the_quick_mask_back() {
    let mut s = quick_mask();
    let made = s.execute("channel.duplicate", json!({"channel": "Alpha 1"})).unwrap();
    click(&mut s, made["channel"].clone());
    assert!(!quick_eye(&s));
    assert!(s.undo());
    assert_eq!(target(&s), ChannelTarget::Composite);
    assert!(quick_eye(&s));
}

/// Redo targets the new channel without the row click, and hides the mask as the click does.
#[test]
fn redoing_new_channel_in_quick_mask_shows_it_alone_again() {
    let mut s = quick_mask();
    s.execute("channel.new", json!({"name": "Alpha 3"})).unwrap();
    assert_eq!(shown(&s), ["Alpha 3"]);
    assert!(s.undo());
    assert_eq!(shown(&s), QUICK_MASK_ROW);
    assert!(s.redo());
    assert_eq!(shown(&s), ["Alpha 3"]);
    click(&mut s, "composite");
    assert_eq!(shown(&s), QUICK_MASK_ROW);
}

#[test]
fn color_and_spot_channels_keep_the_quick_mask_eye() {
    for from_alpha in [false, true] {
        for (channel, eyes) in [("red", ["Red", "Quick Mask"]), ("Ink", ["Ink", "Quick Mask"])] {
            let mut s = quick_mask();
            if from_alpha {
                click(&mut s, "Alpha 1");
            }
            click(&mut s, channel);
            assert_eq!(shown(&s), eyes, "{channel}, after an alpha channel: {from_alpha}");
        }
    }
}

#[test]
fn a_multichannel_document_keeps_the_quick_mask_eye() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.new", json!({"name": "Saved"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for channel in ["Cyan", "Saved"] {
        click(&mut s, channel);
        assert!(quick_eye(&s), "{channel}");
    }
}

/// Passing through an alpha channel does not turn on an eye the user turned off.
#[test]
fn a_quick_mask_hidden_by_hand_stays_hidden() {
    let mut s = quick_mask();
    s.execute("channel.setVisible", json!({"channel": "quickMask", "visible": false})).unwrap();
    click(&mut s, "Alpha 1");
    click(&mut s, "red");
    assert_eq!(shown(&s), ["Red"]);
}

/// The eye turned on and off again over the alpha channel is the user's choice, so it stays off.
#[test]
fn a_quick_mask_hidden_by_hand_over_an_alpha_channel_stays_hidden() {
    for leave in ["red", "delete"] {
        let mut s = quick_mask();
        click(&mut s, "Alpha 1");
        for visible in [true, false] {
            s.execute("channel.setVisible", json!({"channel": "quickMask", "visible": visible})).unwrap();
            assert_eq!(quick_eye(&s), visible);
        }
        if leave == "delete" {
            s.execute("channel.delete", json!({"channel": "Alpha 1"})).unwrap();
        } else {
            click(&mut s, leave);
        }
        assert!(!quick_eye(&s), "{leave}");
    }
}

/// Undoing Exit Quick Mask, by Undo or by a jump in the History panel, shows the targeted alpha channel alone again.
#[test]
fn undoing_exit_quick_mask_shows_the_targeted_alpha_channel_alone_again() {
    for jump in [false, true] {
        let mut s = quick_mask();
        click(&mut s, "Alpha 1");
        let in_quick_mask = s.active().unwrap().history.past_len();
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        assert!(!s.active().unwrap().channel_view.quick_mask_hidden, "exit releases the hide");
        if jump {
            s.execute("history.selectState", json!({"state": in_quick_mask})).unwrap();
        } else {
            assert!(s.undo());
        }
        // The spot channel is above the alpha channels.
        assert_eq!(target(&s), ChannelTarget::Alpha(1), "jump: {jump}");
        assert_eq!(shown(&s), ["Alpha 1"], "jump: {jump}");
        click(&mut s, "composite");
        assert_eq!(shown(&s), QUICK_MASK_ROW, "jump: {jump}");
    }
}

/// A mode change that ends Quick Mask keeps its own `ChangeMode` redo when the targeted alpha channel had hidden the
/// Quick Mask: redo shows the whole image, whatever was targeted after the undo.
#[test]
fn redoing_indexed_color_from_quick_mask_over_an_alpha_target_resets_the_channel_view() {
    let mut s = quick_mask();
    click(&mut s, "Alpha 1");
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert!(s.undo());
    click(&mut s, "Red");
    assert!(s.redo());
    assert_eq!(target(&s), ChannelTarget::Composite);
    let st = s.active().unwrap();
    assert!((0..3).all(|k| st.channel_view.color_visible(k)), "every color channel is shown");
}

/// A History jump past the end of a Quick Mask session releases the eye an alpha channel turned off in it, as the redos
/// it stands for do one by one.
#[test]
fn a_history_jump_past_the_end_of_quick_mask_matches_redo() {
    let reached = |jump: bool| {
        let mut s = quick_mask();
        click(&mut s, "Alpha 1");
        s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert!(s.undo());
        assert!(s.undo());
        assert_eq!(shown(&s), ["Alpha 1"], "jump: {jump}");
        if jump {
            let last = s.active().unwrap().history.past_len() + 2;
            s.execute("history.selectState", json!({"state": last})).unwrap();
        } else {
            assert!(s.redo());
            assert!(s.redo());
        }
        (target(&s), shown(&s))
    };
    assert_eq!(reached(true), reached(false));
}

/// A command may set another target for the length of an edit, as the Pen tool's commit does, and put the alpha target
/// back: the edit must not end the hide the alpha channel made.
#[test]
fn an_edit_under_a_temporary_target_keeps_the_quick_mask_hide_of_the_alpha_channel() {
    let mut s = quick_mask();
    click(&mut s, "Alpha 1");
    let alpha = target(&s);
    for temporary in [ChannelTarget::Composite, ChannelTarget::VectorMask] {
        let st = s.active_mut().unwrap();
        st.channel_view.target = temporary;
        super::fix_view(st);
        st.channel_view.target = alpha;
        assert!(!quick_eye(&s), "{temporary:?}");
    }
    click(&mut s, "composite");
    assert_eq!(shown(&s), QUICK_MASK_ROW);
}

/// The target stays at the same index while the channel there becomes a spot channel, which does not hide the mask.
#[test]
fn a_targeted_channel_made_a_spot_channel_gives_the_quick_mask_eye_back() {
    let mut s = quick_mask();
    click(&mut s, "Alpha 1");
    assert!(!quick_eye(&s));
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
    assert_eq!(shown(&s), ["Alpha 1", "Quick Mask"]);
    click(&mut s, "composite");
    assert_eq!(shown(&s), QUICK_MASK_ROW);
}

/// A jump in the History panel puts a spot channel where the targeted alpha channel was: Channel Options made the
/// channel a spot channel in that state, and the channel keeps its place.
#[test]
fn a_history_jump_that_puts_a_spot_channel_under_the_target_gives_the_quick_mask_eye_back() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.rect", json!({"x": 5, "y": 2, "width": 10, "height": 5})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
    let with_spot = s.active().unwrap().history.past_len();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "masked"})).unwrap();
    assert!(s.active().unwrap().doc.channels[0].spot.is_none());
    click(&mut s, "Alpha 1");
    assert!(!quick_eye(&s));
    s.execute("history.selectState", json!({"state": with_spot})).unwrap();
    assert!(s.active().unwrap().doc.channels[0].spot.is_some());
    assert_eq!(target(&s), ChannelTarget::Alpha(0));
    assert!(quick_eye(&s));
}
