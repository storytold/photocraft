//! #29108: renaming a channel is the history step "Channel Options", as in the reference application.

use serde_json::json;

#[test]
fn renaming_a_channel_adds_one_channel_options_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    let steps = s.active().unwrap().history.past_len();

    s.execute("channel.rename", json!({"channel": 0, "name": "X"})).unwrap();

    let st = s.active().unwrap();
    assert_eq!(st.doc.channels[0].name, "X");
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.history.undo_label(), Some("Channel Options"));
}
