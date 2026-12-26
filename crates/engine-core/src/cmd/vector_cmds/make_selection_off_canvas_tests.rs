//! #29268: a path that runs past the canvas gives a selection that also runs past it, and its feather does not fade at
//! the canvas edge. The values are the measured ones, on a 400 × 300 canvas.

use serde_json::{Value, json};

use super::*;

const CANVAS: Rect = Rect::new(0, 0, 400, 300);

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    json!({"closed": true, "knots": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]})
}

/// A 400 × 300 document whose Work Path has these subpaths.
fn session(subpaths: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": subpaths}})).unwrap();
    s
}

fn select(s: &mut Session, params: Value) {
    s.execute("path.toSelection", params).unwrap();
}

fn bounds(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|sel| sel.content_bounds())
}

/// The strength of the selection at (x, y), 0 to 255.
fn level(s: &Session, x: i32, y: i32) -> u8 {
    let v = s.active().unwrap().doc.selection.as_ref().map_or(0.0, |sel| sel.read_region(Rect::from_xywh(x, y, 1, 1))[0]);
    (v * 255.0).round() as u8
}

fn assert_near(got: Option<Rect>, want: Rect, slack: i32) {
    let got = got.expect("a selection");
    let off = [got.x0 - want.x0, got.y0 - want.y0, got.x1 - want.x1, got.y1 - want.y1];
    assert!(off.iter().all(|d| d.abs() <= slack), "{got:?}, measured {want:?}");
}

#[test]
fn the_selection_keeps_the_part_of_the_path_past_the_canvas() {
    let mut s = session(json!([rect(-50.0, 100.0, 200.0, 200.0)]));
    select(&mut s, json!({}));
    assert_eq!(bounds(&s), Some(Rect::new(-50, 100, 200, 200)));
}

/// With nothing selected, every mode selects the path (#29296).
#[test]
fn every_mode_keeps_the_outside_part_when_nothing_is_selected() {
    for mode in ["add", "subtract", "intersect"] {
        let mut s = session(json!([rect(-50.0, 100.0, 200.0, 200.0)]));
        select(&mut s, json!({"mode": mode}));
        assert_eq!(bounds(&s), Some(Rect::new(-50, 100, 200, 200)), "{mode}");
    }
}

#[test]
fn the_feather_does_not_fade_at_the_canvas_edge() {
    let mut s = session(json!([rect(-50.0, 100.0, 200.0, 200.0)]));
    select(&mut s, json!({"feather": 10}));
    assert_near(bounds(&s), Rect::new(-75, 75, 225, 225), 2);
    assert_eq!(level(&s, 0, 150), 255);
}

#[test]
fn the_feather_of_a_path_inside_the_canvas_goes_on_past_the_edge() {
    let mut s = session(json!([rect(100.0, 100.0, 300.0, 200.0), rect(320.0, 20.0, 380.0, 80.0)]));
    select(&mut s, json!({"feather": 10}));
    assert_near(bounds(&s), Rect::new(75, -5, 405, 225), 2);
}

#[test]
fn moving_the_selection_brings_the_outside_part_in() {
    let mut s = session(json!([rect(-50.0, 100.0, 200.0, 200.0)]));
    select(&mut s, json!({}));
    s.execute("select.transformSelection", json!({"dx": 50, "dy": 0, "stepName": "Move Selection"})).unwrap();
    assert!((0..250).all(|x| level(&s, x, 150) == 255));
    assert_eq!(level(&s, 250, 150), 0);
}

#[test]
fn a_path_outside_the_canvas_combines_with_the_existing_selection() {
    let old = Rect::new(60, 60, 250, 170);
    let cases = [("add", Some(Rect::new(60, 60, 600, 200))), ("subtract", Some(old)), ("intersect", None)];
    for (mode, want) in cases {
        let mut s = session(json!([rect(500.0, 100.0, 600.0, 200.0)]));
        s.execute("select.rect", json!({"x": 60, "y": 60, "width": 190, "height": 110})).unwrap();
        select(&mut s, json!({"mode": mode}));
        assert_eq!(bounds(&s), want, "{mode}");
        assert_eq!(level(&s, 100, 100), if mode == "intersect" { 0 } else { 255 }, "{mode}");
    }
}

/// Also when the feather alone would reach the canvas, and when the path's bounds meet the canvas but the path does not.
#[test]
fn a_path_outside_the_canvas_selects_nothing_by_itself() {
    let past_the_corner = json!([{"closed": true, "knots": [[390, -40], [440, -40], [440, 20]]}]);
    for subpaths in [json!([rect(500.0, 100.0, 600.0, 200.0)]), json!([rect(402.0, 100.0, 600.0, 200.0)]), past_the_corner] {
        for feather in [0, 10] {
            for mode in ["replace", "add", "subtract", "intersect"] {
                let mut s = session(subpaths.clone());
                select(&mut s, json!({"feather": feather, "mode": mode}));
                assert_eq!(bounds(&s), None, "{subpaths}, feather {feather}, {mode}");
            }
        }
    }
}

/// What the command gave before: the path drawn and feathered over exactly the canvas.
fn over_the_canvas(s: &Session, anti_alias: bool, feather: f32) -> Vec<f32> {
    let path = s.active().unwrap().doc.work_path.clone().unwrap();
    let mut mask = vector::fill_rasterizer(&path, vector::DEFAULT_TOLERANCE).render(CANVAS);
    if !anti_alias {
        mask.iter_mut().for_each(|v| *v = if *v >= 0.5 { 1.0 } else { 0.0 });
    }
    let mask = if feather > 0.0 { sel::feather(&mask, 400, 300, feather) } else { mask };
    sel::combine(None, &mask, CANVAS, SelectionMode::Replace).expect("a selection").read_region(CANVAS)
}

#[test]
fn a_path_inside_the_canvas_gives_the_same_pixels_as_before() {
    let curved = json!({"closed": true, "knots": [
        {"anchor": [60.3, 150.7], "in": [40.1, 220.4], "out": [80.6, 20.2]},
        {"anchor": [250.8, 40.9], "in": [180.2, 10.5], "out": [390.4, 90.3]},
        {"anchor": [300.1, 280.6], "in": [360.7, 200.2], "out": [200.9, 299.4]},
    ]});
    for subpaths in [json!([curved]), json!([rect(0.0, 0.0, 400.0, 300.0)]), json!([rect(10.5, 20.25, 90.75, 60.5), curved])] {
        for anti_alias in [true, false] {
            for feather in [0.0f32, 0.4, 6.0, 25.0, 120.0] {
                let mut s = session(subpaths.clone());
                select(&mut s, json!({"feather": feather, "antiAlias": anti_alias}));
                let got = s.active().unwrap().doc.selection.as_ref().unwrap().read_region(CANVAS);
                let before = over_the_canvas(&s, anti_alias, feather);
                let furthest = got.iter().zip(&before).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                // A very wide blur over another area rounds differently, by one level of 255 at most.
                let allowed = if feather > 100.0 { 1.0 / 255.0 + 1e-6 } else { 0.0 };
                assert!(furthest <= allowed, "anti-alias {anti_alias}, feather {feather}: off by {furthest}");
            }
        }
    }
}

#[test]
fn a_huge_path_with_the_largest_feather_stays_within_the_lasso_limit() {
    let mut s = session(json!([rect(-1.0e9, -1.0e9, 1.0e9, 1.0e9)]));
    select(&mut s, json!({"feather": 1000}));
    assert_eq!(bounds(&s), Some(CANVAS.inflate(1024)));
}

/// A mask that takes more than the dense working memory budget past the canvas is refused on every platform, before anything is
/// allocated, and the selection stays.
#[test]
fn a_mask_past_the_working_memory_budget_is_refused_and_keeps_the_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 50000, "height": 50000})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [rect(-1.0e9, -1.0e9, 1.0e9, 1.0e9)]}})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let before = bounds(&s);
    for feather in [0, 5] {
        let err = s.execute("path.toSelection", json!({"feather": feather})).unwrap_err().to_string();
        assert!(err.contains("working memory"), "{err}");
        assert_eq!(bounds(&s), before, "feather {feather}");
    }
}

/// A mask over a big canvas alone is over the budget by itself and was always drawn, so it stays allowed, also when the path or
/// its feather crosses an edge.
#[test]
fn a_mask_over_a_big_canvas_is_not_refused() {
    let canvas = Rect::new(0, 0, 50000, 50000);
    for feather in [0.0, 5.0, 1000.0] {
        for area in [canvas, canvas.inflate(100)] {
            assert!(super::paths::ensure_mask_fits(area, canvas, feather).is_ok(), "{area:?}, feather {feather}");
        }
        assert!(super::paths::ensure_mask_fits(canvas.inflate(8192), canvas, feather).is_err(), "feather {feather}");
    }
}

/// An inverted path covers everything around its shapes. It has no bounds, so the canvas limits it, as before.
#[test]
fn an_inverted_path_keeps_to_the_canvas() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"inverted": true, "subpaths": [rect(100.0, 100.0, 200.0, 200.0)]}})).unwrap();
    select(&mut s, json!({}));
    assert_eq!(bounds(&s), Some(CANVAS));
    assert_eq!((level(&s, 150, 150), level(&s, 20, 20)), (0, 255));
}
