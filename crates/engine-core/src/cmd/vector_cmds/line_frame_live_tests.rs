//! #13250 / #13265: a W or H edit of a live line and its "Scale Paths" name agree with what
//! [`transform_shape`] can keep live.

use super::*;

/// Whether `transform_shape` keeps `live` parametric under `m`.
fn kept_live(live: &LiveShape, m: &Affine) -> bool {
    let mut sh = ShapeLayer { path: vector::shapes::live_path(live), live: Some(live.clone()), ..ShapeLayer::default() };
    transform_shape(&mut sh, m);
    sh.live.is_some()
}

/// A 100 px line with a 1 px long, 5 px wide end arrowhead on a 4 px shaft.
fn short_head() -> LiveShape {
    LiveShape::ArrowLine { from: [100.0, 300.0], to: [200.0, 300.0], weight: 4.0, start: false, end: true, width: 5.0, length: 1.0, concavity: 0.0 }
}

#[test]
fn a_resize_that_would_drop_the_arrowhead_controls_is_refused() {
    let live = short_head();
    // W 5 would make the 1 px head 0.05 px, which the live line can't regenerate.
    assert!(line_frame_scale(&live, 5.0, 5.0).is_none());
    // H 2 would make the 5 px head 2 px wide and the shaft 1.6 px: still representable.
    let m = line_frame_scale(&live, 100.0, 2.0).unwrap();
    assert!(kept_live(&live, &m));
    // H 0.05 would make the head 0.05 px wide: refused.
    assert!(line_frame_scale(&live, 100.0, 0.05).is_none());
}

#[test]
fn the_minimum_size_is_the_smallest_resize_that_keeps_the_line_live() {
    let live = short_head();
    let (min_w, min_h) = line_frame_min_size(&live).unwrap();
    assert!((min_w - 10.0).abs() < 1e-9, "{min_w}");
    assert!((min_h - 0.1).abs() < 1e-9, "{min_h}");
    // A plain line and a line with no arrowheads have no minimum beyond a positive size.
    let plain = LiveShape::Line { from: [0.0, 0.0], to: [10.0, 0.0], weight: 1.0 };
    assert_eq!(line_frame_min_size(&plain), Some((0.0, 0.0)));
    let rect = LiveShape::Rect { rect: [0.0, 0.0, 10.0, 10.0], radii: [0.0; 4] };
    assert_eq!(line_frame_min_size(&rect), None);
}

#[test]
fn every_resize_offered_keeps_the_line_live() {
    let lines = [
        short_head(),
        LiveShape::ArrowLine { from: [10.0, 20.0], to: [130.0, 110.0], weight: 3.0, start: true, end: true, width: 12.0, length: 8.0, concavity: 20.0 },
        LiveShape::Line { from: [10.0, 20.0], to: [130.0, 110.0], weight: 3.0 },
    ];
    for live in &lines {
        for w in [0.25, 1.0, 7.5, 50.0, 99.0, 100.0, 150.0, 1000.0] {
            for h in [0.05, 0.5, 1.0, 2.0, 12.0, 40.0] {
                if let Some(m) = line_frame_scale(live, w, h) {
                    assert!(kept_live(live, &m), "{live:?} {w} x {h}");
                    assert_eq!(is_line_frame_scale(live, &m.m), m != Affine::IDENTITY, "{live:?} {w} x {h}");
                }
            }
        }
    }
}

#[test]
fn scale_paths_is_named_only_when_the_line_stays_live() {
    let live = LiveShape::Line { from: [100.0, 300.0], to: [200.0, 300.0], weight: 4.0 };
    // Its cross-axis term (2^-32) is within a loose tolerance but not the one that keeps the line live.
    let m = Affine { m: [2.0, 2f64.powi(-32), 0.0, 1.0, 0.0, 0.0] };
    assert_eq!(is_line_frame_scale(&live, &m.m), kept_live(&live, &m));
    let plain_scale = Affine { m: [2.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
    assert!(is_line_frame_scale(&live, &plain_scale.m) && kept_live(&live, &plain_scale));
}

#[test]
fn a_size_equal_to_the_reported_minimum_keeps_the_line_live() {
    let lines = [
        short_head(),
        LiveShape::ArrowLine { from: [10.0, 20.0], to: [130.0, 110.0], weight: 3.0, start: true, end: true, width: 12.0, length: 8.0, concavity: 20.0 },
        LiveShape::ArrowLine { from: [0.0, 0.0], to: [37.0, 91.0], weight: 1.7, start: true, end: false, width: 9.0, length: 5.0, concavity: 0.0 },
    ];
    for live in &lines {
        let (min_w, min_h) = line_frame_min_size(live).unwrap();
        let (w, h) = line_frame_size(live).unwrap();
        for (nw, nh) in [(min_w, h), (w, min_h), (min_w, min_h)] {
            let m = line_frame_scale(live, nw, nh).unwrap_or_else(|| panic!("{live:?} refused {nw} x {nh}"));
            assert!(kept_live(live, &m), "{live:?} {nw} x {nh}");
        }
    }
}

#[test]
fn a_line_resized_to_the_minimum_stays_live_through_the_next_edit() {
    let live = short_head();
    let (_, min_h) = line_frame_min_size(&live).unwrap();
    let mut sh = ShapeLayer { path: vector::shapes::live_path(&live), live: Some(live), ..ShapeLayer::default() };
    let m = line_frame_scale(sh.live.as_ref().unwrap(), 100.0, min_h).unwrap();
    transform_shape(&mut sh, &m);
    assert!(sh.live.is_some());
    // The stored head width may sit a few ulps under 1; a translation must keep it live.
    transform_shape(&mut sh, &Affine { m: [1.0, 0.0, 0.0, 1.0, 5.0, 7.0] });
    assert!(sh.live.is_some());
}

/// At the reported minimum the stored line length can sit a few ulps under 1 px: the line stays live, and
/// regenerating it (a later `arrowConcavity` edit) still draws it.
#[test]
fn a_line_at_the_minimum_length_still_draws_after_a_concavity_edit() {
    let live = LiveShape::ArrowLine {
        from: [10.0, 20.0],
        to: [11.0, 21.0],
        weight: 3.0,
        start: false,
        end: true,
        width: 12.0,
        length: std::f64::consts::SQRT_2,
        concavity: 0.0,
    };
    let (min_w, _) = line_frame_min_size(&live).unwrap();
    assert!((min_w - 1.0).abs() < 1e-9, "{min_w}");
    let mut sh = ShapeLayer { path: vector::shapes::live_path(&live), live: Some(live.clone()), ..ShapeLayer::default() };
    let m = line_frame_scale(&live, min_w, 12.0).unwrap();
    transform_shape(&mut sh, &m);
    let Some(LiveShape::ArrowLine { from, to, weight, start, end, width, length, .. }) = sh.live.clone() else {
        panic!("the line stays live at its minimum: {:?}", sh.live);
    };
    assert!(!sh.path.subpaths.is_empty());
    let edited = LiveShape::ArrowLine { from, to, weight, start, end, width, length, concavity: 20.0 };
    assert!(!vector::shapes::live_path(&edited).subpaths.is_empty(), "{edited:?}");
}

/// #25882: at its 1 px minimum, a line far from the origin given a very large H keeps its length: every H at or
/// above the minimum applies, keeps the line live and still draws it, however large the edit's translation.
#[test]
fn a_very_large_height_at_the_minimum_length_still_applies_and_draws() {
    let live = LiveShape::ArrowLine { from: [400.0, 300.0], to: [400.6, 300.8], weight: 4.0, start: false, end: true, width: 5.0, length: 1.0, concavity: 0.0 };
    let (min_w, min_h) = line_frame_min_size(&live).unwrap();
    let (w, _) = line_frame_size(&live).unwrap();
    assert!(w >= min_w);
    for i in 0..=300 {
        let h = 16.0 + (300000.0 - 16.0) * f64::from(i) / 300.0;
        assert!(h >= min_h);
        let m = line_frame_scale(&live, w, h).unwrap_or_else(|| panic!("H {h} is refused"));
        let mut sh = ShapeLayer { path: vector::shapes::live_path(&live), live: Some(live.clone()), ..ShapeLayer::default() };
        transform_shape(&mut sh, &m);
        let Some(edited) = sh.live.clone() else { panic!("H {h} drops the live line") };
        assert!(!vector::shapes::live_path(&edited).subpaths.is_empty(), "H {h}: {edited:?} still draws");
    }
}
