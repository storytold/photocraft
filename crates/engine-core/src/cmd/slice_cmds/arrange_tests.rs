//! `slice.arrange` (#26575): Slice Select's Bring to Front, Bring Forward, Send Backward and Send to Back, as measured
//! in the reference application on user slices P [20,20,80,60], Q [200,100,300,180] and R [450,250,500,280], drawn in
//! that order (R on top).

use crate::Session;
use photocraft_doc::slices;
use serde_json::{Value, json};

/// The document with P, Q and R, and their ids.
fn session() -> (Session, [u32; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let mut ids = [0; 3];
    for (slot, rect) in ids.iter_mut().zip([[20, 20, 60, 40], [200, 100, 100, 80], [450, 250, 50, 30]]) {
        *slot = s.execute("slice.new", json!({"rect": rect})).unwrap()["slice"].as_u64().unwrap() as u32;
    }
    (s, ids)
}

/// The stored slices' ids, topmost first.
fn top_first(s: &Session) -> Vec<u32> {
    s.active().unwrap().doc.slices.list.iter().rev().map(|sl| sl.id).collect()
}

/// Each stored slice's display number, by id.
fn numbers(s: &Session) -> Vec<(Option<u32>, usize)> {
    let mut numbers: Vec<_> = slices::resolve(&s.active().unwrap().doc).into_iter().map(|r| (r.id, r.number)).collect();
    numbers.sort_unstable();
    numbers
}

fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.entries().last().cloned())
}

#[test]
fn each_direction_moves_q_as_measured_with_its_history_name_and_keeps_the_numbers() {
    for (direction, expected, label) in [
        ("front", ["Q", "R", "P"], "Bring Slice to Front"),
        ("forward", ["Q", "R", "P"], "Bring Slice Forward"),
        ("backward", ["R", "P", "Q"], "Send Slice Backward"),
        ("back", ["R", "P", "Q"], "Send Slice to Back"),
    ] {
        let (mut s, [p, q, r]) = session();
        let name = |id: u32| [(p, "P"), (q, "Q"), (r, "R")].into_iter().find(|(each, _)| *each == id).map(|(_, name)| name).unwrap();
        assert_eq!(top_first(&s).into_iter().map(name).collect::<Vec<_>>(), ["R", "Q", "P"], "R is on top before");
        let (numbers_before, (past, _)) = (numbers(&s), history(&s));

        let out = s.execute("slice.arrange", json!({"slice": q, "direction": direction})).unwrap();
        assert_eq!(out["moved"], json!(true), "{direction}");
        assert_eq!(top_first(&s).into_iter().map(name).collect::<Vec<_>>(), expected, "{direction}");
        assert_eq!(history(&s), (past + 1, Some(label.to_string())), "{direction}");
        assert_eq!(numbers(&s), numbers_before, "{direction}: the numbers follow the canvas, not the order");

        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(top_first(&s).into_iter().map(name).collect::<Vec<_>>(), ["R", "Q", "P"], "{direction}: one undo restores the order");
    }
}

#[test]
fn a_slice_already_at_that_end_changes_nothing() {
    let (mut s, [p, _, r]) = session();
    let (order, past) = (top_first(&s), history(&s).0);
    for (slice, direction) in [(r, "front"), (r, "forward"), (p, "backward"), (p, "back")] {
        let out = s.execute("slice.arrange", json!({"slice": slice, "direction": direction})).unwrap();
        assert_eq!(out["moved"], json!(false), "{direction}");
    }
    assert_eq!((top_first(&s), history(&s).0), (order, past), "no change and no history step");
}

#[test]
fn an_unknown_direction_an_auto_slice_or_a_missing_slice_is_refused_and_changes_nothing() {
    let (mut s, [_, q, _]) = session();
    let auto =
        slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id.is_none()).map(|r| r.number).expect("the canvas around the slices has auto slices");
    let (order, past) = (top_first(&s), history(&s).0);
    let refused: [Value; 4] = [
        json!({"slice": q, "direction": "sideways"}),
        json!({"slice": q}),
        json!({"number": auto, "direction": "front"}),
        json!({"slice": 9999, "direction": "front"}),
    ];
    for params in refused {
        assert!(s.execute("slice.arrange", params.clone()).is_err(), "{params}");
    }
    assert_eq!((top_first(&s), history(&s).0), (order, past));
}
