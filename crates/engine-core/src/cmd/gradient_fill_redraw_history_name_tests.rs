//! #12014: a canvas drag on a selected Gradient fill layer records "Redraw gradient"; every other caller of
//! `gradient.fill.set` (the Properties panel, the control channel) keeps "Edit Gradient Fill".
use super::*;
use crate::Session;

fn last(s: &Session) -> Option<String> {
    s.active().and_then(|st| st.history.entries().last().map(ToString::to_string))
}

fn session_with_fill() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute(CREATE, json!({"from": [0, 0], "to": [40, 0]})).unwrap();
    s
}

#[test]
fn a_canvas_redraw_is_redraw_gradient_and_the_other_callers_keep_their_name() {
    let mut s = session_with_fill();
    assert_eq!(last(&s).as_deref(), Some("New Gradient Fill Layer"));
    s.execute(SET, json!({"from": [0, 10], "to": [40, 30], "gesture": "redraw"})).unwrap();
    assert_eq!(last(&s).as_deref(), Some("Redraw gradient"));
    s.execute(SET, json!({"from": [5, 0], "to": [30, 0]})).unwrap();
    assert_eq!(last(&s).as_deref(), Some("Edit Gradient Fill"));
}
