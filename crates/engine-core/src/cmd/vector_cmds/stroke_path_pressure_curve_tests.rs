//! #29320: Simulate Pressure rises in a straight line from 0 at a subpath's start to full at half its length and falls
//! back to 0 at its end.

use super::{ART_HISTORY_MAX_POINTS, simplify, stroke_points};

/// Each point's pressure must lie on the straight ramp for its distance along the path. The paths below are 200 px long
/// with whole-pixel sides, so the points are 1 px apart and a point's index is its distance.
fn assert_linear_taper(pts: &[(f64, f64)], closed: bool) {
    let out = stroke_points(pts, closed, true);
    assert_eq!(out.len(), 201);
    for (d, p) in out.iter().enumerate() {
        let want = d.min(200 - d) as f32 / 100.0;
        assert!((p.pressure - want).abs() < 1e-5, "at {d} px: {} instead of {want}", p.pressure);
    }
}

#[test]
fn simulated_pressure_rises_and_falls_evenly_on_an_open_path() {
    assert_linear_taper(&[(0.0, 0.0), (200.0, 0.0)], false);
}

#[test]
fn simulated_pressure_tapers_a_closed_path_from_its_first_point() {
    assert_linear_taper(&[(0.0, 0.0), (50.0, 0.0), (50.0, 50.0), (0.0, 50.0)], true);
}

#[test]
fn without_simulated_pressure_every_point_is_full() {
    assert!(stroke_points(&[(0.0, 0.0), (200.0, 0.0)], false, false).iter().all(|p| p.pressure == 1.0));
}

#[test]
fn art_history_simplification_keeps_points_along_a_long_zigzag() {
    let line: Vec<_> = (0..6000).map(|i| (f64::from(i), f64::from(i % 2))).collect();
    let cap = ART_HISTORY_MAX_POINTS;
    assert_eq!(simplify(line[..cap].to_vec(), cap), line[..cap]);

    let reduced = simplify(line.clone(), cap);
    assert!(reduced.len() <= cap);
    assert_eq!(reduced.first(), line.first());
    assert_eq!(reduced.last(), line.last());
    assert!(reduced.windows(2).all(|pair| (0.0..=4.0).contains(&(pair[1].0 - pair[0].0))));
}
