//! #30275: Flame refuses paths whose total length is outside `[50, 50_000]` pixels.

use photocraft_doc::{Knot, NamedPath, Path, Subpath};
use photocraft_geom::Point;
use serde_json::json;

use crate::Session;
use crate::render_cmds::{FLAME, FLAME_PATH_TOO_LONG, FLAME_PATH_TOO_SHORT, flame_path_length_refusal};

fn session_with_path(path: Path) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 120})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("set path", |doc, _| {
        doc.work_path = Some(path);
        Ok(())
    })
    .unwrap();
    s
}

fn line_subpath(x0: f64, y0: f64, x1: f64, y1: f64) -> Subpath {
    Subpath { knots: vec![Knot::corner(x0, y0), Knot::corner(x1, y1)], closed: false, ..Default::default() }
}

fn straight_path(length: f64) -> Path {
    Path { subpaths: vec![line_subpath(10.0, 60.0, 10.0 + length, 60.0)], ..Default::default() }
}

/// Asserts both the shared dialog guard and the command refuse with `expected` and change nothing.
fn assert_refused(s: &mut Session, expected: &str) {
    let snapshot = |s: &Session| (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let before = snapshot(s);
    assert_eq!(flame_path_length_refusal(s), Some(expected));
    assert!(expected.contains("50") && expected.contains("50,000"), "message names both limits: {expected}");
    for params in [json!({}), json!({"newLayer": true})] {
        let err = s.execute(FLAME, params).unwrap_err().to_string();
        assert_eq!(err, expected);
    }
    assert!(snapshot(s) == before, "refused Flame left document and history unchanged");
}

fn assert_draws(s: &mut Session) {
    assert_eq!(flame_path_length_refusal(s), None);
    let r = s.execute(FLAME, json!({"width": 16, "length": 40, "flameLines": 4, "quality": "draft"})).unwrap();
    assert_eq!(r["usedPath"], json!(true));
    assert!(!r["bounds"].is_null());
}

#[test]
fn short_paths_under_50_px_are_refused_and_50_px_works() {
    for len in [0.0, 30.0, 49.0] {
        let mut s = session_with_path(straight_path(len));
        assert_refused(&mut s, FLAME_PATH_TOO_SHORT);
    }
    // Single anchor point has zero length.
    let single_point = Path { subpaths: vec![Subpath { knots: vec![Knot::corner(20.0, 20.0)], closed: false, ..Default::default() }], ..Default::default() };
    assert_refused(&mut session_with_path(single_point), FLAME_PATH_TOO_SHORT);

    let mut exact = session_with_path(straight_path(50.0));
    assert_draws(&mut exact);
}

#[test]
fn long_paths_over_50000_px_are_refused_and_50000_px_works() {
    let mut over = session_with_path(straight_path(50_001.0));
    assert_refused(&mut over, FLAME_PATH_TOO_LONG);

    let mut exact = session_with_path(straight_path(50_000.0));
    assert_draws(&mut exact);
}

#[test]
fn multiple_subpaths_are_checked_by_combined_length() {
    let too_short = Path { subpaths: vec![line_subpath(10.0, 20.0, 30.0, 20.0), line_subpath(10.0, 40.0, 30.0, 40.0)], ..Default::default() };
    assert_refused(&mut session_with_path(too_short), FLAME_PATH_TOO_SHORT);

    let exact_min = Path { subpaths: vec![line_subpath(10.0, 20.0, 35.0, 20.0), line_subpath(10.0, 40.0, 35.0, 40.0)], ..Default::default() };
    assert_draws(&mut session_with_path(exact_min));

    let too_long = Path { subpaths: vec![line_subpath(0.0, 20.0, 30_000.0, 20.0), line_subpath(0.0, 40.0, 30_000.0, 40.0)], ..Default::default() };
    assert_refused(&mut session_with_path(too_long), FLAME_PATH_TOO_LONG);
}

#[test]
fn curved_bezier_and_closed_subpaths_use_arc_length() {
    // Straight chord is 30 px (< 50 px), but the cubic arch's arc length exceeds 50 px.
    let arch = Subpath {
        knots: vec![
            Knot { anchor: Point::new(20.0, 80.0), in_ctrl: Point::new(20.0, 80.0), out_ctrl: Point::new(20.0, 20.0), smooth: false },
            Knot { anchor: Point::new(50.0, 80.0), in_ctrl: Point::new(50.0, 20.0), out_ctrl: Point::new(50.0, 80.0), smooth: false },
        ],
        closed: false,
        ..Default::default()
    };
    assert_draws(&mut session_with_path(Path { subpaths: vec![arch], ..Default::default() }));

    // Closed square of side 10 px has perimeter 40 px (< 50 px); side 12.5 px has perimeter 50 px.
    let square = |side: f64| {
        let mut sub = Subpath::polygon(&[(20.0, 20.0), (20.0 + side, 20.0), (20.0 + side, 20.0 + side), (20.0, 20.0 + side)]);
        sub.closed = true;
        Path { subpaths: vec![sub], ..Default::default() }
    };
    assert_refused(&mut session_with_path(square(10.0)), FLAME_PATH_TOO_SHORT);
    assert_draws(&mut session_with_path(square(12.5)));
}

#[test]
fn named_saved_path_param_is_checked_and_no_path_has_no_length_refusal() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 120})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(flame_path_length_refusal(&s), None);

    s.edit("paths", |doc, _| {
        doc.work_path = Some(straight_path(30.0));
        doc.paths.push(NamedPath { name: "Long".into(), path: straight_path(80.0), psd_raw: None, symmetry: None });
        doc.paths.push(NamedPath { name: "Short".into(), path: straight_path(20.0), psd_raw: None, symmetry: None });
        Ok(())
    })
    .unwrap();

    // Default uses the 30 px work path and is refused.
    assert_refused(&mut s, FLAME_PATH_TOO_SHORT);

    // Explicit short saved path is refused without mutating state.
    let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let err = s.execute(FLAME, json!({"path": "Short"})).unwrap_err().to_string();
    assert_eq!(err, FLAME_PATH_TOO_SHORT);
    assert!((s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len()) == before);

    // Explicit long saved path succeeds.
    let r = s.execute(FLAME, json!({"path": "Long", "width": 16, "length": 40, "flameLines": 4, "quality": "draft"})).unwrap();
    assert_eq!(r["usedPath"], json!(true));
}

#[test]
fn refused_flame_leaves_floating_selection_and_history_unchanged() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 120})).unwrap();
    s.edit("paths", |doc, _| {
        doc.work_path = Some(straight_path(30.0));
        doc.paths.push(NamedPath { name: "Short".into(), path: straight_path(20.0), psd_raw: None, symmetry: None });
        doc.paths.push(NamedPath { name: "Long".into(), path: straight_path(80.0), psd_raw: None, symmetry: None });
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 6, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some());

    let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for params in [json!({}), json!({"path": "Short"})] {
        let err = s.execute(FLAME, params).unwrap_err().to_string();
        assert_eq!(err, FLAME_PATH_TOO_SHORT);
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "floating selection must remain floating after refused Flame");
        assert!(st.doc == before.0, "document must remain unchanged after refused Flame");
        assert_eq!(st.history.past_len(), before.1, "history must remain unchanged after refused Flame");
    }

    // A valid named path still drops the floating selection and draws Flame.
    let r = s.execute(FLAME, json!({"path": "Long", "width": 16, "length": 40, "flameLines": 4, "quality": "draft"})).unwrap();
    assert_eq!(r["usedPath"], json!(true));
    assert!(s.active().unwrap().floating.is_none());
}
