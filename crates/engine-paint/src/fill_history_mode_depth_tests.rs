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

    /// The names of the channels of `now` in the state `then`, where each of them is read from; `-` for one that isn't there.
    fn read_from(now: &photocraft_doc::Document, then: &photocraft_doc::Document) -> Vec<String> {
        (0..now.channels.len()).map(|i| now.channel_in(i, then).map_or("-".to_string(), |k| then.channels[k].name.clone())).collect()
    }

    /// Whatever becomes of the list, the names, the kinds and the pixels.
    #[test]
    fn every_channel_is_read_from_itself_in_the_older_state() {
        let spot = |name: &str| ("channel.newSpot", json!({"name": name, "fromSelection": false}));
        let rename = |channel: usize, name: &str| ("channel.rename", json!({"channel": channel, "name": name}));
        let kind = |channel: usize, indicates: &str| ("channel.options", json!({"channel": channel, "indicates": indicates}));
        let paint = |channel: usize| ("edit.fill", json!({"contents": "white", "target": {"channel": channel}}));
        let delete = |channel: usize| ("channel.delete", json!({"channel": channel}));
        // The older state holds two spot channels, `S1` and `S2`, then `A1` and `A2`.
        for (steps, read) in [
            (vec![spot("New")], "S1 S2 - A1 A2"),
            (vec![("channel.new", json!({"name": "New"}))], "S1 S2 A1 A2 -"),
            (vec![("channel.duplicate", json!({"channel": 2}))], "S1 S2 A1 A2 -"),
            (vec![("channel.move", json!({"channel": 3, "to": 0}))], "A2 S1 S2 A1"),
            (vec![delete(0)], "S2 A1 A2"),
            (vec![delete(0), spot("S1")], "S2 - A1 A2"),
            (vec![("image.mode.multichannel", json!({}))], "- - - S1 S2 A1 A2"),
            // A name goes to another channel, or to a new one after its own was renamed and painted over.
            (vec![rename(2, "Z"), rename(3, "A1")], "S1 S2 A1 A2"),
            (vec![rename(0, "Ink"), paint(0), spot("S1")], "S1 S2 - A1 A2"),
            (vec![spot("A1"), kind(3, "spot")], "S1 S2 - A1 A2"),
            // An alpha channel turned into a spot channel before a new one is made, and the other way round.
            (vec![kind(2, "spot"), spot("New")], "S1 S2 A1 - A2"),
            (vec![kind(1, "masked"), spot("New")], "S1 - S2 A1 A2"),
        ] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
            for name in ["A1", "A2"] {
                s.execute("channel.new", json!({"name": name})).unwrap();
            }
            for name in ["S1", "S2"] {
                s.execute("channel.newSpot", json!({"name": name, "fromSelection": false})).unwrap();
            }
            let then = s.active().unwrap().doc.clone();
            for (command, params) in &steps {
                s.execute(command, params.clone()).unwrap();
            }
            assert_eq!(read_from(&s.active().unwrap().doc, &then).join(" "), read, "{steps:?}");
        }
    }

    /// File › Revert reads the channels again, so none of them is one an earlier state holds.
    #[test]
    fn the_names_tell_the_channels_apart_in_a_state_from_before_a_revert() {
        let (s, state) = with_a_spot_after(&["Alpha 1", "Alpha 2"]);
        let st = s.active().unwrap();
        let mut read_again = (*st.doc).clone();
        for channel in &mut read_again.channels {
            channel.id = Default::default();
        }
        assert_eq!(read_from(&read_again, &st.history.state(state).unwrap()), ["-", "Alpha 1", "Alpha 2"]);
    }
}
