//! A click with the Art History Brush beside the image (on the pasteboard) adds one unchanged "Art
//! History Brush" state, as in the reference application; refusals there add none (#27170).

use super::art_history_noop_state_tests::{held_back_session, pixels, steps, stroke};
use super::*;

/// A click at `at` on the pasteboard of the 48 x 32 document, at the default tolerance.
fn click(s: &mut Session, at: [i32; 2], extra: Value) -> Result<Value> {
    let mut p = json!({"points": [at], "tolerance": 0});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    stroke(s, p)
}

#[track_caller]
fn adds_one_unchanged_state(s: &mut Session, at: [i32; 2], extra: Value) {
    let case = format!("{at:?} {extra}");
    let (before, n) = (pixels(s), steps(s));
    let r = click(s, at, extra).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert!(r["damage"].is_null(), "{case}: {r}");
    assert_eq!(steps(s), n + 1, "{case}: one state");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Art History Brush"), "{case}");
    assert_eq!(pixels(s), before, "{case}: no pixel changed");
}

#[test]
fn a_click_on_the_pasteboard_adds_one_unchanged_state() {
    let mut s = held_back_session(8);
    assert!(s.active().unwrap().doc.background().is_some(), "the Background's own locks don't count as Lock Transparency");
    for at in [[-300, 16], [400, 16], [24, -300], [24, 400]] {
        adds_one_unchanged_state(&mut s, at, json!({}));
    }
    adds_one_unchanged_state(&mut s, [-300, 16], json!({"tolerance": 90}));

    s.execute("layer.new.layer", json!({})).unwrap();
    let state = steps(&s);
    adds_one_unchanged_state(&mut s, [-300, 16], json!({"state": state}));
}

/// The tip reaches over the edge, but the stroke starts too far out to take a colour.
#[test]
fn a_click_whose_tip_overlaps_the_canvas_without_painting_adds_one_state() {
    adds_one_unchanged_state(&mut held_back_session(8), [-49, 16], json!({"size": 100, "area": 0, "style": "dab"}));
}

/// Strokes too large to stamp are cut to the canvas, which leaves nothing of one beside it.
#[test]
fn a_click_with_a_huge_tip_adds_one_state() {
    adds_one_unchanged_state(&mut held_back_session(8), [-20000, 16], json!({"size": 5000}));
}

#[test]
fn refusals_on_the_pasteboard_add_no_state() {
    for (name, props) in [("hidden", json!({"visible": false})), ("locked", json!({"locks": {"pixels": true}}))] {
        let mut s = held_back_session(8);
        s.execute("layer.setProps", props).unwrap();
        let n = steps(&s);
        assert!(click(&mut s, [-300, 16], json!({})).is_err(), "{name}");
        assert_eq!(steps(&s), n, "{name}");
    }
    let mut s = held_back_session(8);
    let n = steps(&s);
    assert!(click(&mut s, [-300, 16], json!({"state": 99})).is_err(), "no source");
    assert_eq!(steps(&s), n, "no source");
}

/// Not measured, so these stay without a state: a stroke wholly outside a selection, and a layer
/// with locked transparency.
#[test]
fn a_selection_or_locked_transparency_keeps_the_pasteboard_click_quiet() {
    let mut s = held_back_session(8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    let n = steps(&s);
    click(&mut s, [-300, 16], json!({})).unwrap();
    assert_eq!(steps(&s), n, "outside the selection");

    let mut s = held_back_session(8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    let n = steps(&s);
    click(&mut s, [-300, 16], json!({"state": n})).unwrap();
    assert_eq!(steps(&s), n, "locked transparency");
}

/// The shell's click that only commits a typed value.
#[test]
fn pasteboard_state_off_records_only_a_stroke_that_paints() {
    let mut s = held_back_session(8);
    let n = steps(&s);
    for size in [8, 5000] {
        click(&mut s, [-20000, 16], json!({"pasteboardState": false, "size": size})).unwrap();
        assert_eq!(steps(&s), n, "size {size}");
    }
    let before = pixels(&s);
    click(&mut s, [-2, 16], json!({"pasteboardState": false})).unwrap();
    assert_eq!(steps(&s), n + 1);
    assert_ne!(pixels(&s), before);
}

/// Beside the edge, where only the tolerance keeps the tip from painting (#12636).
#[test]
fn pasteboard_state_off_also_covers_a_stroke_held_back_by_the_tolerance() {
    let mut s = held_back_session(8);
    let held = json!({"tolerance": 100, "size": 12, "area": 0, "style": "dab"});
    adds_one_unchanged_state(&mut s, [-2, 16], held.clone());
    let (before, n) = (pixels(&s), steps(&s));
    let mut off = held;
    off["pasteboardState"] = json!(false);
    click(&mut s, [-2, 16], off.clone()).unwrap();
    assert_eq!((steps(&s), pixels(&s)), (n, before.clone()));
    // The starts a held press adds can lie on the canvas.
    off["points"] = json!([[-2, 16], [11, 17]]);
    stroke(&mut s, off.clone()).unwrap();
    assert_eq!((steps(&s), pixels(&s)), (n, before.clone()), "held");
    off["tolerance"] = json!(0);
    click(&mut s, [-2, 16], off).unwrap();
    assert_ne!(pixels(&s), before, "the tolerance held it back");
}
