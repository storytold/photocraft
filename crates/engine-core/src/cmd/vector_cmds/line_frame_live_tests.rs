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

/// #33235: an end handle's drag of the line 400,300 to 600,400. The start, Alt and arrowhead cases are the reference
/// application's measured ones; the arrowhead's point includes the pixel between the press and the end.
#[test]
fn an_end_drag_only_changes_the_length() {
    let plain = |from, to| LiveShape::Line { from, to, weight: 20.0 };
    let arrow = |to, end, length| LiveShape::ArrowLine { from: [400.0, 300.0], to, weight: 20.0, start: false, end, width: 60.0, length, concavity: 0.0 };
    let (from, to) = ([400.0, 300.0], [600.0, 400.0]);
    let u = [2.0 / 5f64.sqrt(), 1.0 / 5f64.sqrt()];
    for (live, moves_to, at, alt, want) in [
        (plain(from, to), true, [698.0, 454.0], false, plain(from, [700.0, 450.0])),
        (plain(from, to), false, [300.0, 300.0], false, plain([320.0, 260.0], to)),
        (plain(from, to), true, [650.0, 250.0], true, plain([420.0, 310.0], [580.0, 390.0])),
        (arrow(to, true, 40.0), true, [691.0, 461.0], false, arrow([697.2, 448.6], true, 59.44)),
        // No arrowhead on: its length stays too.
        (arrow(to, false, 10.0), true, [698.0, 454.0], false, arrow([700.0, 450.0], false, 10.0)),
        // Past the other end the line stops at 1 px.
        (plain(from, to), true, [0.0, 0.0], false, plain(from, [400.0 + u[0], 300.0 + u[1]])),
    ] {
        let (got, _) = line_end_dragged(&live, moves_to, at, alt).expect("the end moves");
        let numbers = |l: &LiveShape| match l {
            LiveShape::Line { from, to, weight } => vec![from[0], from[1], to[0], to[1], *weight],
            LiveShape::ArrowLine { from, to, weight, width, length, .. } => vec![from[0], from[1], to[0], to[1], *weight, *width, *length],
            _ => panic!("a line, not {l:?}"),
        };
        assert!(numbers(&got).iter().zip(numbers(&want)).all(|(g, w)| (g - w).abs() < 0.05), "{got:?} vs {want:?}");
        assert_eq!(line_end_dragged(&live, true, to, false), None, "no movement is no edit");
        assert_eq!(line_end_dragged(&live, true, [f64::NAN, 400.0], false), None);
    }
}

/// #33981: a side handle's drag of the line 400,300 to 600,400. The first case is the reference application's measured
/// one; the others follow its rule that the opposite side stays.
#[test]
fn a_side_drag_only_changes_the_thickness() {
    let (from, to) = ([400.0, 300.0], [600.0, 400.0]);
    let plain = LiveShape::Line { from, to, weight: 20.0 };
    let arrow = LiveShape::ArrowLine { from, to, weight: 20.0, start: false, end: true, width: 60.0, length: 40.0, concavity: 0.0 };
    // An arrowhead far narrower than its line, whose width stops on its own.
    let narrow = LiveShape::ArrowLine { from, to, weight: 20.0, start: false, end: true, width: 1.0, length: 40.0, concavity: 0.0 };
    // Across the line, to its right.
    let n = [-1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt()];
    let off = |by: f64| [500.0 + n[0] * by, 350.0 + n[1] * by];
    let size = |l: &LiveShape| match *l {
        LiveShape::Line { from, to, weight } => (from, to, weight, 0.0, 0.0),
        LiveShape::ArrowLine { from, to, weight, width, length, .. } => (from, to, weight, width, length),
        _ => panic!("a line, not {l:?}"),
    };
    // The pointer of the measured drag went from 487,377 to 473,404, and the handle with it.
    let handle = line_sides(&arrow).unwrap()[1];
    for (live, right, at, alt, weight, width, moved) in [
        (&arrow, true, [handle[0] - 14.0, handle[1] + 27.0], false, 30.14, 90.41, 15.2),
        (&plain, true, off(25.0), false, 35.0, 0.0, 7.5),
        (&plain, false, off(-25.0), false, 35.0, 0.0, -7.5),
        (&plain, false, off(-25.0), true, 50.0, 0.0, 0.0),
        // Past the side that stays the line lies on the other side of it; just short of it, the line is as thin as it gets.
        (&plain, true, off(-40.0), false, 30.0, 0.0, -25.0),
        (&plain, true, off(-9.99), false, 0.1, 0.0, -9.95),
        (&arrow, true, off(-29.99), false, 0.1, 0.1, -29.95),
        (&narrow, true, off(-9.0), false, 1.0, 0.1, -9.5),
    ] {
        let (got, recorded) = line_side_dragged(live, right, at, alt).expect("the side moves");
        let factor = recorded["factor"].as_f64().unwrap().abs();
        let thickness = |l| line_frame_size(l).unwrap().1;
        assert!((thickness(&got) - thickness(live) * factor).abs() < 1e-6, "the recorded factor is the one shown: {recorded} {got:?}");
        let (a, b, w, head, length) = size(&got);
        let near = |g: f64, w: f64| (g - w).abs() < 0.03;
        assert!(near(w, weight) && near(head, width) && length == size(live).4, "{got:?}, expected {weight} {width}");
        let ends = [(a, from), (b, to)];
        assert!(ends.iter().all(|(g, o)| near(g[0], o[0] + n[0] * moved) && near(g[1], o[1] + n[1] * moved)), "{got:?}, moved {moved}");
    }
    // Exactly onto the axis with Alt, or onto the opposite side without, neither side went past it.
    let level = LiveShape::Line { from: [0.0, 0.0], to: [100.0, 0.0], weight: 20.0 };
    for (line, centre, n) in [(&level, [50.0, 0.0], [0.0, 1.0]), (&plain, [500.0, 350.0], n)] {
        for (right, side) in [(true, 1.0), (false, -1.0)] {
            for (alt, across) in [(true, 0.0), (false, -10.0 * side)] {
                let at = [centre[0] + n[0] * across, centre[1] + n[1] * across];
                let factor = line_side_dragged(line, right, at, alt).unwrap().1["factor"].as_f64().unwrap();
                assert!(factor > 0.0, "{line:?}, right: {right}, alt: {alt}: {factor}");
            }
        }
    }
    assert_eq!(line_side_dragged(&plain, true, off(10.0), false), None, "no movement is no edit");
    assert_eq!(line_side_dragged(&plain, true, [f64::NAN, 0.0], false), None);
    assert_eq!(line_side_dragged(&LiveShape::Line { from, to, weight: 0.0 }, true, off(5.0), false), None, "nothing to scale");
}
