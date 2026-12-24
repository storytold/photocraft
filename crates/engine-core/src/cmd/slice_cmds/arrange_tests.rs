//! `slice.arrange` (#26575): Slice Select's Bring to Front, Bring Forward, Send Backward and Send to Back, as measured
//! in the reference application on user slices P [20,20,80,60], Q [200,100,300,180] and R [450,250,500,280], drawn in
//! that order (R on top).

use crate::Session;
use photocraft_doc::slices;
use photocraft_geom::Rect;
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

/// A floating selection over a layer, with `session()`'s slices: a piece that moved but is not dropped yet.
fn with_floating_piece() -> (Session, [u32; 3]) {
    let (mut s, ids) = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    (s, ids)
}

#[test]
fn a_refused_call_leaves_a_floating_piece_floating() {
    let (mut s, [_, q, _]) = with_floating_piece();
    let auto = slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id.is_none()).map(|r| r.number).unwrap();
    let (order, past) = (top_first(&s), history(&s).0);
    let refused: [Value; 6] = [
        json!({"slice": q, "direction": "sideways"}),
        json!({"slice": q}),
        json!({"direction": "front"}),
        json!({"number": auto, "direction": "front"}),
        json!({"slice": 9999, "direction": "front"}),
        json!({"slice": q, "direction": "front", "slices": "x"}),
    ];
    for params in refused {
        assert!(s.execute("slice.arrange", params.clone()).is_err(), "{params}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{params}: the selection still floats");
        assert_eq!((top_first(&s), history(&s).0), (order.clone(), past), "{params}");
    }
}

#[test]
fn a_call_that_moves_nothing_leaves_a_floating_piece_floating() {
    let (mut s, [p, _, r]) = with_floating_piece();
    let past = history(&s).0;
    for (slice, direction) in [(r, "front"), (r, "forward"), (p, "backward"), (p, "back")] {
        let out = s.execute("slice.arrange", json!({"slice": slice, "direction": direction})).unwrap();
        assert_eq!(out["moved"], json!(false), "{direction}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{direction}: the selection still floats");
        assert_eq!(history(&s).0, past, "{direction}: no history step");
    }
}

#[test]
fn a_call_that_moves_a_slice_drops_a_floating_piece_first() {
    let (mut s, [p, _, _]) = with_floating_piece();
    assert_eq!(s.execute("slice.arrange", json!({"slice": p, "direction": "front"})).unwrap()["moved"], json!(true));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "the piece was placed before the slice moved");
}

#[test]
fn the_enabled_check_judges_the_call_it_is_given() {
    let (s, [p, q, _]) = session();
    assert!(s.is_enabled("slice.arrange"), "the menu-wide query sees the document's slices");
    assert!(s.is_enabled_with("slice.arrange", &json!({"slice": q, "direction": "front"})));
    assert!(s.is_enabled_with("slice.arrange", &json!({"slice": p, "direction": "back"})), "an endpoint no-op is accepted, it only moves nothing");
    for params in [json!({}), json!({"slice": q}), json!({"slice": q, "direction": "up"}), json!({"slice": 9999, "direction": "front"})] {
        assert!(!s.is_enabled_with("slice.arrange", &params), "{params}");
    }
}

#[test]
fn arranging_overlapping_slices_keeps_each_slice_by_id_though_a_number_can_change_hands() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let mut draw = |rect: [i32; 4]| s.execute("slice.new", json!({"rect": rect})).unwrap()["slice"].as_u64().unwrap() as u32;
    let (a, b) = (draw([0, 0, 100, 50]), draw([0, 0, 50, 100]));
    let first_piece_of = |s: &Session| slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.number == 1).and_then(|r| r.id);
    assert_eq!(first_piece_of(&s), Some(b), "B is on top, and its piece starts at the top left");

    s.execute("slice.arrange", json!({"slice": a, "direction": "front"})).unwrap();
    assert_eq!(top_first(&s), [a, b], "the slice named by id moved");
    assert_eq!(first_piece_of(&s), Some(a), "number 1 now addresses the other slice");
    let rect_of = |s: &Session, id: u32| s.active().unwrap().doc.slices.get(id).unwrap().rect;
    assert_eq!((rect_of(&s, a), rect_of(&s, b)), (Rect::new(0, 0, 100, 50), Rect::new(0, 0, 50, 100)), "each id keeps its own rect");
}
