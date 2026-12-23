//! #27575: Split Channels calls each new document `<document>_<channel>` with the channel's whole
//! name, and its one history state "Split Channels", as the reference application does. Duotone is
//! not measured and keeps the one-letter name and the state it had.

use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::Session;

/// An 8 x 6 document called `name` in `mode`.
fn document(name: &str, mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": name, "width": 8, "height": 6, "mode": mode, "background": "white"})).unwrap();
    s
}

fn names(s: &Session) -> Vec<String> {
    s.documents().iter().map(|d| d.doc.name.clone()).collect()
}

fn split(s: &mut Session) -> Value {
    s.execute("channel.split", json!({})).unwrap()
}

#[test]
fn each_mode_names_its_documents_after_the_whole_channel_name() {
    for (mode, want) in [
        ("rgb", &["oracle_Red", "oracle_Green", "oracle_Blue"][..]),
        ("cmyk", &["oracle_Cyan", "oracle_Magenta", "oracle_Yellow", "oracle_Black"]),
        ("lab", &["oracle_Lightness", "oracle_a", "oracle_b"]),
    ] {
        let mut s = document("oracle", mode);
        split(&mut s);
        assert_eq!(names(&s), want, "{mode}");
    }
}

#[test]
fn a_grayscale_document_gives_gray_and_its_alpha_channel() {
    let mut s = document("oracle", "gray");
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    split(&mut s);
    assert_eq!(names(&s), ["oracle_Gray", "oracle_Alpha 1"]);
}

#[test]
fn alpha_and_spot_channels_keep_their_whole_name_after_the_colors() {
    let mut s = document("oracle", "rgb");
    s.execute("channel.newSpot", json!({"name": "Spot 1"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    split(&mut s);
    assert_eq!(names(&s), ["oracle_Red", "oracle_Green", "oracle_Blue", "oracle_Spot 1", "oracle_Alpha 1"]);
}

#[test]
fn an_extension_in_the_name_stays() {
    let mut s = document("file.psd", "rgb");
    split(&mut s);
    assert_eq!(names(&s)[0], "file.psd_Red");
}

#[test]
fn two_channels_with_one_name_give_two_documents_with_one_name() {
    let mut s = document("oracle", "rgb");
    for _ in 0..2 {
        let made = s.execute("channel.new", json!({})).unwrap()["channel"].clone();
        s.execute("channel.rename", json!({"channel": made, "name": "X"})).unwrap();
    }
    split(&mut s);
    assert_eq!(names(&s)[3..], ["oracle_X", "oracle_X"]);
}

#[test]
fn every_new_document_starts_at_split_channels_with_nothing_to_undo() {
    let mut s = document("oracle", "rgb");
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Spot 1"})).unwrap();
    split(&mut s);
    assert_eq!(s.documents().len(), 5);
    for d in s.documents() {
        assert_eq!(d.history.entries(), ["Split Channels"], "{}", d.doc.name);
        assert!(!d.history.can_undo(), "{}", d.doc.name);
        assert!(!d.is_dirty(), "{}: naming the state is not an edit", d.doc.name);
    }
}

#[test]
fn a_kept_original_keeps_its_place_and_history_and_the_last_document_is_active() {
    let mut s = document("oracle", "rgb");
    let before = s.active().unwrap().history.entries();
    let reply = s.execute("channel.split", json!({"closeOriginal": false})).unwrap();
    assert_eq!(reply["documents"], json!([1, 2, 3]));
    assert_eq!(names(&s), ["oracle", "oracle_Red", "oracle_Green", "oracle_Blue"]);
    assert_eq!(s.documents()[0].history.entries(), before);
    assert_eq!(s.active_index(), Some(3));
}

#[test]
fn a_duotone_document_keeps_its_short_name_and_first_state() {
    let mut s = document("oracle", "gray");
    s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Duotone);
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    split(&mut s);
    assert_eq!(names(&s), ["oracle_G", "oracle_Alpha 1"]);
    for d in s.documents() {
        assert_eq!(d.history.entries(), ["Open"], "{}", d.doc.name);
    }
}
