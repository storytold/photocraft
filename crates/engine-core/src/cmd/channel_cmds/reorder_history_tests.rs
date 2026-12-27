//! #27566: moving a channel in the Channels panel is the history step "Rearrange Channels", as in
//! the reference application.

use serde_json::{Value, json};

use crate::Session;

/// An RGB document with the alpha channels Alpha 1, Alpha 2 and Alpha 3.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    for _ in 0..3 {
        s.execute("channel.new", json!({})).unwrap();
    }
    assert_eq!(order(&s), ["Alpha 1", "Alpha 2", "Alpha 3"]);
    s
}

fn order(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

fn history(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

/// Drags Alpha 3 to `to` among the alpha channels.
fn move_alpha_3(s: &mut Session, to: usize) -> Value {
    s.execute("channel.move", json!({"channel": "Alpha 3", "to": to})).unwrap()
}

#[test]
fn moving_a_channel_adds_one_step_named_rearrange_channels() {
    let mut s = session();
    let mut want = history(&s);
    let reply = move_alpha_3(&mut s, 0);
    assert_eq!(reply, json!({"channel": 0}));
    assert_eq!(order(&s), ["Alpha 3", "Alpha 1", "Alpha 2"]);
    want.push("Rearrange Channels".into());
    assert_eq!(history(&s), want);
}

#[test]
fn undo_and_redo_of_the_step_switch_between_the_two_orders() {
    let mut s = session();
    move_alpha_3(&mut s, 0);
    assert!(s.undo());
    assert_eq!(order(&s), ["Alpha 1", "Alpha 2", "Alpha 3"]);
    assert!(s.redo());
    assert_eq!(order(&s), ["Alpha 3", "Alpha 1", "Alpha 2"]);
}

#[test]
fn a_channel_moved_to_its_own_place_adds_no_step() {
    let mut s = session();
    let before = history(&s);
    assert_eq!(move_alpha_3(&mut s, 2), json!({"channel": 2}));
    assert_eq!(history(&s), before);
}
