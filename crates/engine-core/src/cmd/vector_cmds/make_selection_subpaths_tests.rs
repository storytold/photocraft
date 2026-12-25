//! #29267: `path.toSelection` and the commands that share its code take `subpaths`, the parts of the path to select, as
//! `path.fill` and `path.stroke` do. Without the key the whole path is used, as before.

use serde_json::{Value, json};

use super::*;

/// The measured document: 400 × 300 with a saved path of two rectangles, the large one 100,100 to 300,200 and the small one
/// 320,20 to 380,80.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| json!({"closed": true, "knots": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]});
    let path = json!({"subpaths": [rect(100.0, 100.0, 300.0, 200.0), rect(320.0, 20.0, 380.0, 80.0)]});
    s.execute("path.set", json!({"name": "Path 1", "path": path})).unwrap();
    s
}

fn select(s: &mut Session, command: &str, extra: Value) {
    let mut params = json!({"name": "Path 1"});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute(command, params).unwrap();
}

/// How much of the pixel (x, y) is selected, 0 to 1.
fn at(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |sel| sel.read_region(Rect::from_xywh(x, y, 1, 1))[0])
}

fn bounds(s: &Session) -> Rect {
    s.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds()
}

/// The centres of the large and the small rectangle: which of them are selected.
fn selected(s: &Session) -> [bool; 2] {
    [at(s, 200, 150) > 0.99, at(s, 350, 50) > 0.99]
}

#[test]
fn only_the_listed_part_is_selected_with_its_feather() {
    let mut s = session();
    select(&mut s, "path.toSelection", json!({"subpaths": [1], "feather": 6}));
    let (got, want) = (bounds(&s), Rect::new(304, 4, 396, 96));
    let off = [got.x0 - want.x0, got.y0 - want.y0, got.x1 - want.x1, got.y1 - want.y1];
    assert!(off.iter().all(|d| d.abs() <= 1), "{got:?}, measured {want:?}");
}

#[test]
fn without_the_key_or_with_every_part_the_whole_path_is_selected() {
    for extra in [json!({}), json!({"subpaths": null}), json!({"subpaths": [1, 0]})] {
        let mut s = session();
        select(&mut s, "path.toSelection", extra.clone());
        assert_eq!(selected(&s), [true, true], "{extra}");
        assert_eq!(bounds(&s), Rect::new(100, 20, 380, 200), "{extra}");
    }
}

/// Each combining operation as a `mode` and as its own command, over a selection of the whole canvas or of the small
/// rectangle's left half.
#[test]
fn the_operations_combine_the_listed_part_only() {
    let whole = json!({"x": 0, "y": 0, "width": 400, "height": 300});
    let half = json!({"x": 320, "y": 20, "width": 30, "height": 60});
    let cases = [
        ("add", "path.addToSelection", half.clone(), [false, true], Rect::new(320, 20, 380, 80)),
        ("subtract", "path.subtractFromSelection", whole.clone(), [true, false], Rect::new(0, 0, 400, 300)),
        ("intersect", "path.intersectWithSelection", whole, [false, true], Rect::new(320, 20, 380, 80)),
        ("replace", "path.toSelection", half, [false, true], Rect::new(320, 20, 380, 80)),
    ];
    for (mode, command, before, want, extent) in cases {
        for (command, extra) in [("path.toSelection", json!({"subpaths": [1], "mode": mode})), (command, json!({"subpaths": [1]}))] {
            let mut s = session();
            s.execute("select.rect", before.clone()).unwrap();
            select(&mut s, command, extra);
            assert_eq!((selected(&s), bounds(&s)), (want, extent), "{mode} with {command}");
        }
    }
}

#[test]
fn a_bad_list_is_refused_and_changes_nothing() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let steps = |s: &Session| s.active().unwrap().history.past_len();
    let before = steps(&s);
    for list in [json!([]), json!([2]), json!([-1]), json!([0.5]), json!(["0"]), json!(1), json!([u64::MAX])] {
        for command in ["path.toSelection", "path.addToSelection", "path.subtractFromSelection", "path.intersectWithSelection"] {
            assert!(s.execute(command, json!({"name": "Path 1", "subpaths": list.clone()})).is_err(), "{command} takes {list}");
            assert_eq!((steps(&s), bounds(&s)), (before, Rect::new(10, 10, 30, 30)), "{command} with {list}");
        }
    }
}

#[test]
fn a_bad_list_leaves_a_floating_selection_floating() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let steps = |s: &Session| s.active().unwrap().history.past_len();
    let floating = |s: &Session| crate::float_cmds::floating(s.active().unwrap()).is_some();
    let before = steps(&s);
    for command in ["path.toSelection", "path.addToSelection", "path.subtractFromSelection", "path.intersectWithSelection"] {
        assert!(s.execute(command, json!({"name": "Path 1", "subpaths": [2]})).is_err(), "{command}");
        assert_eq!((floating(&s), steps(&s)), (true, before), "{command}");
    }
    select(&mut s, "path.toSelection", json!({"subpaths": [1]}));
    assert_eq!((floating(&s), selected(&s)), (false, [false, true]));
}
