//! A new spot channel made from the selection takes its place (#32125).

use serde_json::json;

use crate::Session;

/// A document with its left half selected.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    s
}

fn selected(s: &Session) -> bool {
    s.active().unwrap().doc.selection.is_some()
}

/// The ink of the last channel in both halves.
fn ink(s: &Session) -> [f32; 2] {
    let channel = &s.active().unwrap().doc.channels.last().unwrap().surface;
    [4, 12].map(|x| channel.pixel(x, 4)[0])
}

#[test]
fn the_selection_becomes_the_ink_in_one_step() {
    let mut s = session();
    let states = s.active().unwrap().history.past_len();
    s.execute("channel.newSpot", json!({})).unwrap();
    assert_eq!((ink(&s), selected(&s)), ([1.0, 0.0], false));
    assert_eq!(s.active().unwrap().history.past_len(), states + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.channels.is_empty() && selected(&s), "undo brings the selection back");
}

#[test]
fn a_channel_that_does_not_use_the_selection_keeps_it() {
    let mut s = session();
    s.execute("channel.newSpot", json!({"fromSelection": false})).unwrap();
    assert_eq!((ink(&s), selected(&s)), ([0.0, 0.0], true));
    s.execute("channel.new", json!({"fill": "selection"})).unwrap();
    assert!(selected(&s), "New Channel is another command");
}
