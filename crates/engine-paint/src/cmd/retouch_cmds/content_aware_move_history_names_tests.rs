//! History step name of the lasso the Content-Aware Move Tool draws with (#12184); the plain Lasso
//! tool keeps "Lasso". The move's own step name is checked in `content_aware_move_refusal_tests`.

use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 128, "height": 64, "depth": 8, "mode": "rgb"})).unwrap();
    s
}

fn last_step(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

const TRIANGLE: [[i32; 2]; 3] = [[16, 22], [36, 22], [16, 42]];

#[test]
fn the_lasso_is_named_for_the_tool_that_drew_it() {
    let mut s = session();
    s.execute("select.lasso", json!({"points": TRIANGLE})).unwrap();
    assert_eq!(last_step(&s).as_deref(), Some("Lasso"), "the Lasso tool sends no name");
    for mode in ["replace", "add", "subtract", "intersect"] {
        s.execute("select.lasso", json!({"points": TRIANGLE, "mode": mode, "historyName": "Content-Aware Move Tool"})).unwrap();
        assert_eq!(last_step(&s).as_deref(), Some("Content-Aware Move Tool"), "{mode}");
    }
    s.execute("select.lasso", json!({"points": TRIANGLE, "polygonal": true, "historyName": "Content-Aware Move Tool"})).unwrap();
    assert_eq!(last_step(&s).as_deref(), Some("Polygonal Lasso"), "the Polygonal Lasso keeps its own name");
}

#[test]
fn a_hostile_history_name_is_refused_without_a_step() {
    let mut s = session();
    let steps = s.active().unwrap().history.past_len();
    for name in [json!(""), json!("   "), json!("x".repeat(65)), json!("a\nb"), json!(7), json!(["Patch Tool"])] {
        assert!(s.execute("select.lasso", json!({"points": TRIANGLE, "historyName": name})).is_err(), "{name}");
    }
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
