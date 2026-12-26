//! Scripted `path.toSelection` (#29296): every mode selects the path when nothing is selected, and a feather
//! outside 0..250 is brought into range.

use photocraft_algo::selection as sel;
use serde_json::{Value, json};

use crate::Session;

const MODES: [&str; 4] = ["replace", "add", "subtract", "intersect"];

/// A 400 x 300 document with a square work path from (`left`, 50) spanning 200 px, and no selection.
fn session(left: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let right = left + 200;
    s.execute("path.set", json!({"path": {"subpaths": [{"knots": [[left, 50], [right, 50], [right, 250], [left, 250]]}]}})).unwrap();
    s
}

fn mask(s: &Session) -> Vec<f32> {
    let d = &s.active().unwrap().doc;
    sel::mask_from_surface(d.selection.as_ref(), d.bounds())
}

fn make(opts: Value) -> (Value, Vec<f32>) {
    let mut s = session(100);
    let out = s.execute("path.toSelection", opts).unwrap();
    let mask = mask(&s);
    (out, mask)
}

#[test]
fn every_mode_selects_the_path_when_nothing_is_selected() {
    let (_, replaced) = make(json!({"mode": "replace"}));
    assert!(replaced[150 * 400 + 200] > 0.99);
    for mode in MODES {
        let (out, got) = make(json!({"mode": mode}));
        assert_eq!(out["selected"], true, "{mode}");
        assert!(got == replaced, "{mode} differs from replace");
    }
    for id in ["path.addToSelection", "path.subtractFromSelection", "path.intersectWithSelection"] {
        let mut s = session(100);
        s.execute(id, json!({})).unwrap();
        assert!(mask(&s) == replaced, "{id} differs from replace");
    }
}

#[test]
fn a_path_off_the_canvas_selects_nothing_in_every_mode() {
    for mode in MODES {
        let mut s = session(1000);
        let out = s.execute("path.toSelection", json!({"mode": mode})).unwrap();
        assert_eq!(out["selected"], false, "{mode}");
        assert!(s.active().unwrap().doc.selection.is_none(), "{mode}");
    }
}

#[test]
fn a_feather_out_of_range_is_brought_into_range() {
    for (given, used) in [(300.0, 250.0), (1000.0, 250.0), (-3.0, 0.0)] {
        let (_, got) = make(json!({"feather": given}));
        let (_, expected) = make(json!({"feather": used}));
        assert!(got == expected, "feather {given} differs from {used}");
    }
}
