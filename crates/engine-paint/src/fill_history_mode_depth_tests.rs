//! Fill › History refuses a source state of another colour mode or bit depth than the document,
//! adding no state and changing no pixel, and fills again once they match (#17463). Both
//! `edit.fill` with `contents: "history"` and ⌘⌥⌫ (`edit.fillHistory`) are checked. An Indexed Color document
//! refuses History whatever the source (#17476).

use serde_json::{Value, json};

use crate::Session;

const FILLS: [(&str, &str); 2] = [("edit.fill", "contents"), ("edit.fillHistory", "")];

/// Rows Open (white), Fill (red), Fill (white), with the red row as the History Brush source.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    s.execute("history.setSource", json!({"state": 1})).unwrap();
    s
}

fn rows(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

/// Only `edit.fill` takes `contents`; the key command sets it itself.
fn params(key: &str) -> Value {
    if key.is_empty() { json!({}) } else { json!({ key: "history" }) }
}

fn refused(s: &mut Session, case: &str) {
    refused_with(s, case, "colour mode and bit depth");
}

fn refused_with(s: &mut Session, case: &str, why: &str) {
    for (cmd, key) in FILLS {
        let (before, n) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let e = s.execute(cmd, params(key)).expect_err(&format!("{case}: {cmd}")).to_string();
        assert!(e.contains(why), "{case}: {cmd}: {e}");
        assert_eq!(s.active().unwrap().history.past_len(), n, "{case}: {cmd}: no state");
        assert!(s.active().unwrap().doc == before, "{case}: {cmd}: no pixel changed");
    }
}

/// Both commands fill from the source: the pixels change, one state named "Fill" is added (each
/// fill is undone before the next command runs).
fn fills(s: &mut Session, case: &str) {
    for (cmd, key) in FILLS {
        let (before, n) = (s.active().unwrap().doc.clone(), rows(s));
        s.execute(cmd, params(key)).unwrap_or_else(|e| panic!("{case}: {cmd}: {e}"));
        assert_eq!(rows(s), n + 1, "{case}: {cmd}: one state");
        assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Fill"), "{case}: {cmd}");
        assert!(s.active().unwrap().doc != before, "{case}: {cmd}: the red source filled");
        s.execute("history.undo", json!({})).unwrap();
    }
}

#[test]
fn another_mode_or_depth_than_the_source_is_refused() {
    let changes = ["image.mode.bits16", "image.mode.bits32", "image.mode.lab", "image.mode.grayscale", "image.mode.cmyk"];
    for change in changes {
        let mut s = session();
        s.execute(change, json!({})).unwrap();
        refused(&mut s, change);
    }
    let mut s = session();
    s.execute("image.mode.indexedColor", json!({})).unwrap();
    refused_with(&mut s, "image.mode.indexedColor", INDEXED);
}

/// The refusal of History in any Indexed Color document (#17476).
const INDEXED: &str = "not available in Indexed Color";

#[test]
fn a_matching_mode_and_depth_fills_again() {
    for (there, back) in [("image.mode.bits16", "image.mode.bits8"), ("image.mode.lab", "image.mode.rgb")] {
        let mut s = session();
        s.execute(there, json!({})).unwrap();
        s.execute(back, json!({})).unwrap();
        fills(&mut s, &format!("{there} and back"));
    }
}

/// What counts is the source state: a source taken after the conversion fills. In Indexed Color History stays
/// refused even then (#17476).
#[test]
fn a_source_set_to_the_converted_state_fills() {
    for change in ["image.mode.bits16", "image.mode.indexedColor"] {
        let mut s = session();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute(change, json!({})).unwrap();
        let converted = rows(&s) - 1;
        s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
        s.execute("history.setSource", json!({"state": converted})).unwrap();
        if change == "image.mode.indexedColor" {
            refused_with(&mut s, change, INDEXED);
        } else {
            fills(&mut s, change);
        }
    }
}

#[test]
fn a_16_bit_source_with_an_8_bit_current_state_is_refused() {
    let mut s = session();
    s.execute("image.mode.bits16", json!({})).unwrap();
    let converted = rows(&s) - 1;
    s.execute("history.setSource", json!({"state": converted})).unwrap();
    s.execute("history.selectState", json!({"state": converted - 1})).unwrap();
    refused(&mut s, "stepped back to 8 bit");
}

/// Changes that keep the colour mode, bit depth and canvas size are not part of the rule.
#[test]
fn changes_outside_the_rule_keep_filling() {
    let changes = [
        ("image.imageSize", json!({"resolution": 144, "resample": "none"})),
        ("edit.convertToProfile", json!({"profile": "display-p3", "intent": "relative"})),
        ("image.imageRotation.180", json!({})),
        ("image.imageRotation.flipCanvasHorizontal", json!({})),
    ];
    for (change, p) in changes {
        let mut s = session();
        s.execute(change, p).unwrap();
        fills(&mut s, change);
    }
}

/// History Brush and Fill › History read an older state's saved channel where that channel sat
/// then, not at its index now: a new spot channel moves the alpha channels up by one (#27562).
mod channel_index {
    use serde_json::json;

    use crate::Session;

    fn tone(s: &Session, channel: usize) -> f32 {
        s.active().unwrap().doc.channels[channel].surface.sample_channel(4, 4, 0)
    }

    fn fill(s: &mut Session, contents: &str, channel: usize) {
        s.execute("edit.fill", json!({"contents": contents, "target": {"channel": channel}})).unwrap();
    }

    /// `Alpha 1` black and `Alpha 2` white, then a spot channel in front of them; the state before it.
    fn with_a_spot_after(channels: &[&str]) -> (Session, usize) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
        for name in channels {
            s.execute("channel.new", json!({"name": name})).unwrap();
        }
        for (i, contents) in ["black", "white"].into_iter().take(channels.len()).enumerate() {
            fill(&mut s, contents, i);
        }
        let before = s.active().unwrap().history.past_len();
        s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false})).unwrap();
        (s, before)
    }

    #[test]
    fn fill_history_reads_the_channel_the_state_held_not_its_neighbour() {
        let (mut s, state) = with_a_spot_after(&["Alpha 1", "Alpha 2"]);
        // `Alpha 1` is channel 1 now; the older state holds `Alpha 2` there.
        fill(&mut s, "white", 1);
        assert_eq!(tone(&s, 1), 1.0);
        s.execute("edit.fill", json!({"contents": "history", "state": state, "target": {"channel": 1}})).unwrap();
        assert_eq!(tone(&s, 1), 0.0, "Alpha 1 comes back as it was");
        assert_eq!(tone(&s, 2), 1.0, "Alpha 2 is not touched");
    }

    #[test]
    fn the_older_state_has_no_channel_at_the_new_index() {
        let (mut s, state) = with_a_spot_after(&["Alpha 1"]);
        // The older state has one channel, so index 1 does not exist there.
        fill(&mut s, "white", 1);
        s.execute("edit.fill", json!({"contents": "history", "state": state, "target": {"channel": 1}})).unwrap();
        assert_eq!(tone(&s, 1), 0.0);
    }

    #[test]
    fn a_new_spot_channel_has_nothing_to_bring_back_from_the_state_before_it() {
        let (mut s, state) = with_a_spot_after(&["Alpha 1"]);
        fill(&mut s, "white", 0);
        // The older state holds `Alpha 1`, black, at the index of `Ink`.
        let refused = s.execute("edit.fill", json!({"contents": "history", "state": state, "target": {"channel": 0}}));
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(tone(&s, 0), 1.0);
    }

    /// Only spot channels added or deleted at the top of the list move the place a channel is read from.
    #[test]
    fn a_channel_is_read_from_its_place_less_the_new_or_deleted_spot_channels() {
        let list = |names: &str| {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
            let mut doc = (*s.active().unwrap().doc).clone();
            for name in names.split_whitespace() {
                let surface = photocraft_raster::Surface::new(crate::channel_cmds::channel_format(&doc));
                // A star marks a spot channel.
                let mut channel = photocraft_doc::AlphaChannel::new(name.trim_end_matches('*'), surface);
                channel.spot = name.ends_with('*').then_some((photocraft_color::Color::rgb(1.0, 0.0, 0.0), 0.0));
                doc.channels.push(channel);
            }
            doc
        };
        // The list in the older state, the list now, and the place each of its channels is read from.
        for (then, now, places) in [
            ("a b", "s* a b", vec![2, 0, 1]),
            ("a b", "s* t* a b", vec![2, 2, 0, 1]),
            ("s* a", "s* t* a", vec![0, 2, 1]),
            ("a", "s* a new", vec![1, 0, 1]),
            ("a t*", "s* a t*", vec![2, 0, 1]),
            ("s* a b", "a b", vec![1, 2]),
            // An alpha channel deleted, made or renamed besides.
            ("a b", "s* a", vec![2, 0]),
            ("s* a", "a new", vec![1, 2]),
            ("a", "s* other", vec![1, 0]),
            ("s* a", "other", vec![1]),
            // A channel turned into a spot channel or back: alone, with renamed channels, and with a new spot channel.
            ("a b", "a* b", vec![0, 1]),
            ("a b", "a* other", vec![0, 1]),
            ("s* a", "s a", vec![0, 1]),
            ("s* a", "other a", vec![0, 1]),
            ("a b", "a* s* b", vec![0, 2, 1]),
            ("a b", "s* a* b", vec![2, 0, 1]),
            ("t* a b", "t* s* a* u* b", vec![0, 3, 1, 3, 2]),
            // One of several spot channels deleted.
            ("s* t* u* a", "s* u* a", vec![0, 2, 3]),
            ("s* t* a", "t* a", vec![1, 2]),
            // Moved and deleted alpha channels: the place decides, as before.
            ("a b c", "c a b", vec![0, 1, 2]),
            ("a b", "b", vec![0]),
        ] {
            let (source, current) = (list(then), list(now));
            let read: Vec<usize> = (0..current.channels.len()).map(|i| crate::history_source::source_channel_index(&current, &source, i)).collect();
            assert_eq!(read, places, "{then} -> {now}");
        }
    }

    #[test]
    fn a_channel_that_was_renamed_keeps_its_index() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
        s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
        let before = s.active().unwrap().doc.clone();
        s.execute("channel.rename", json!({"channel": 0, "name": "Edges"})).unwrap();
        assert_eq!(crate::history_source::source_channel_index(&s.active().unwrap().doc, &before, 0), 0);
        assert_eq!(crate::history_source::source_channel_index(&s.active().unwrap().doc, &before, 5), 5);
    }
}
