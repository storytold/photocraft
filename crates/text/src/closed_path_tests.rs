//! Closed-path regression fixtures use the same four cubic knots as the shape ellipse.
use super::*;
use photocraft_doc::Knot;
use photocraft_geom::Point;

fn ellipse() -> Subpath {
    let k = 0.552_284_749_830_793_4;
    let point = |x, y| Point::new(x, y);
    Subpath {
        closed: true,
        knots: vec![
            Knot::smooth(point(100.0, 0.0), point(100.0 - 100.0 * k, 0.0), point(100.0 + 100.0 * k, 0.0)),
            Knot::smooth(point(200.0, 60.0), point(200.0, 60.0 - 60.0 * k), point(200.0, 60.0 + 60.0 * k)),
            Knot::smooth(point(100.0, 120.0), point(100.0 + 100.0 * k, 120.0), point(100.0 - 100.0 * k, 120.0)),
            Knot::smooth(point(0.0, 60.0), point(0.0, 60.0 + 60.0 * k), point(0.0, 60.0 - 60.0 * k)),
        ],
        op: Default::default(),
    }
}

fn centre(m: [f64; 6], x: f64) -> (f64, f64) {
    (m[0] * x + m[4], m[1] * x + m[5])
}

/// Proves glyph positions on a closed rectangle wrap continuously past the top-left seam.
#[test]
fn closed_rectangle_left_edge_continues_past_the_top_left_seam() {
    let p = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    let start = arc_length_at(&p, false, 0.0, 50.0).unwrap();
    assert!((start - 350.0).abs() < 1e-6);
    let f = PathFrame::new(&p, start as f32, None, false).unwrap();
    let m = f.frame(75.0).expect("glyph after the seam remains on the closed path");
    let q = centre(m, 75.0);
    assert!((q.0 - 25.0).abs() < 1e-6 && q.1.abs() < 1e-6, "{q:?}");
    assert_eq!(&m[..4], &[1.0, 0.0, -0.0, 1.0], "text now travels right on the top side");
    assert_eq!(f.apply(75.0, 0.0), q, "caret and glyph use the same wrapped parameter");
}

/// Verifies glyph frames remain visible across ellipse seams in both normal and flipped directions.
#[test]
fn closed_ellipse_upper_left_and_apex_cross_the_seam_in_both_directions() {
    for reverse in [false, true] {
        let mut p = ellipse();
        if reverse {
            p.knots.reverse();
            for k in &mut p.knots {
                std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
            }
        }
        for flip in [false, true] {
            let whole = PathFrame::new(&p, 0.0, None, flip).unwrap();
            let length = whole.length();
            for remaining in [0.001, 0.2, 30.0] {
                let start = (length - remaining) as f32;
                let f = PathFrame::new(&p, start, None, flip).unwrap();
                let x = remaining + 15.0;
                let m = f.frame(x).expect("ellipse glyph after the seam must remain visible");
                let (point, tangent) = whole.at((f64::from(start) + x).rem_euclid(length));
                let actual = centre(m, x);
                assert!((actual.0 - point.0).hypot(actual.1 - point.1) < 1e-6);
                assert!((m[0] - tangent.0).abs() < 1e-6 && (m[1] - tangent.1).abs() < 1e-6);
                assert!((m[0] * m[3] - m[1] * m[2] - 1.0).abs() < 1e-6, "no reflection or scale jump");
                let before = f.apply(remaining - 0.001, 0.0);
                let after = f.apply(remaining + 0.001, 0.0);
                assert!((before.0 - after.0).hypot(before.1 - after.1) < 0.01, "seam is continuous");
            }
        }
    }
}

/// Ensures text placed along closed curves renders at most one lap without duplicate glyph centers.
#[test]
fn closed_path_shows_one_lap_without_repeating_glyph_centres() {
    let p = ellipse();
    let length = PathFrame::new(&p, 0.0, None, false).unwrap().length();
    let f = PathFrame::new(&p, (length - 5.0) as f32, None, false).unwrap();
    let mut points = Vec::new();
    for i in 0..100 {
        let x = length * i as f64 / 100.0;
        let m = f.frame(x).expect("one complete lap is available from the text origin");
        points.push(centre(m, x));
    }
    for (i, a) in points.iter().enumerate() {
        assert!(points.iter().skip(i + 1).all(|b| (a.0 - b.0).hypot(a.1 - b.1) > 0.01));
    }
    assert!(f.frame(length).is_none(), "the first repeated location is overflow, not another lap");
    assert!(f.frame(length + 20.0).is_none());
}

/// Verifies open path frames clip out-of-range glyphs while preserving endpoint tangent vectors.
#[test]
fn open_path_clipping_offsets_and_end_tangents_stay_unchanged() {
    let p = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0)]);
    for flip in [false, true] {
        let f = PathFrame::new(&p, 25.0, None, flip).unwrap();
        assert!(f.frame(-26.0).is_none());
        assert!(f.frame(-25.0).is_some());
        assert!(f.frame(75.0).is_some());
        assert!(f.frame(76.0).is_none());
        let q = f.apply(100.0, 0.0);
        assert!((q.0 - if flip { -25.0 } else { 125.0 }).abs() < 1e-9 && q.1.abs() < 1e-9);
    }
}

/// Proves alignment on closed paths restricts glyph placement to a single lap from the left edge.
#[test]
fn closed_path_alignment_uses_one_lap_from_the_text_left_edge() {
    let p = ellipse();
    let length = PathFrame::new(&p, 0.0, None, false).unwrap().length();
    for left in [-length / 2.0, -length, 0.0] {
        let shape = TextShape::Path { path: p.clone(), start: (length - 5.0) as f32, end: None, flip: false, lower_half: false };
        let warp = Warp::on_path_with_text_start(&shape, left).unwrap();
        assert!(matches!(warp.place_glyph(left + 0.5), Placement::Frame(_)));
        assert!(matches!(warp.place_glyph(left + length - 0.5), Placement::Frame(_)));
        assert_eq!(warp.place_glyph(left - 0.5), Placement::Hidden);
        assert_eq!(warp.place_glyph(left + length + 0.5), Placement::Hidden);
        // The origin and tangent at each text coordinate are independent of clipping alignment.
        let reference = Warp::on_path(&shape).unwrap();
        assert_eq!(warp.apply(left, 0.0), reference.apply(left, 0.0));
    }
}

/// Verifies start offsets wrap modularly on closed paths and non-finite coordinates are hidden.
#[test]
fn closed_path_start_offsets_wrap_and_invalid_coordinates_are_hidden() {
    let p = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    for start in [-10.0, 0.0, 400.0, 790.0] {
        let f = PathFrame::new(&p, start, None, false).unwrap();
        let reference = PathFrame::new(&p, start.rem_euclid(400.0), None, false).unwrap();
        assert_eq!(f.frame(20.0), reference.frame(20.0));
        assert!(f.frame(f64::NAN).is_none());
        assert!(f.frame(f64::INFINITY).is_none());
    }
}

/// Ensures caret hit projection round-trips coordinates across closed seams and open offsets.
#[test]
fn caret_projection_roundtrips_closed_seams_and_open_offsets() {
    let p = ellipse();
    let length = PathFrame::new(&p, 0.0, None, false).unwrap().length();
    for flip in [false, true] {
        for left in [0.0, -length / 2.0, -length] {
            let shape = TextShape::Path { path: p.clone(), start: (length - 20.0) as f32, end: None, flip, lower_half: false };
            let w = Warp::on_path_with_text_start(&shape, left).unwrap();
            for x in [left + 0.5, left + 50.0, left + length / 2.0, left + length - 0.5] {
                let point = w.apply(x, 0.0);
                let actual = w.path_text_x(point.0, point.1).unwrap();
                assert!((actual - x).abs() < 1e-6, "caret must not jump to start after seam: {actual} vs {x}");
            }
        }
        let shape = TextShape::Path { path: Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0)]), start: 25.0, end: None, flip, lower_half: false };
        let w = Warp::on_path(&shape).unwrap();
        let x = w.path_text_x(40.0, 0.0).unwrap();
        assert!((x - if flip { 35.0 } else { 15.0 }).abs() < 1e-9);
    }
}

/// Verifies caret hit testing projects onto the explicit range origin rather than jumping across closed path seams.
#[test]
fn explicit_range_caret_uses_range_origin_across_seam() {
    let path = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    for flip in [false, true] {
        let shape = TextShape::Path { path: path.clone(), start: 390.0, end: Some(470.0), flip, lower_half: false };
        for left in [20.0, 40.0] {
            let w = Warp::on_path_with_text_start(&shape, left).unwrap();
            for x in [left, 60.0, 79.0] {
                let p = w.apply(x, 0.0);
                assert!((w.path_text_x(p.0, p.1).unwrap() - x).abs() < 1e-6);
                assert!((w.path_text_x_near_text(p.0, p.1, 80.0).unwrap() - x).abs() < 1e-6);
            }
            let p = w.apply(10.0, 0.0);
            assert!((w.path_text_x_near_text(p.0, p.1, 80.0).unwrap() - left).abs() < 1e-6);
        }
    }
}

/// Ensures caret projections in the unoccupied interval of a closed path snap to the nearest visible endpoint across either side of the gap.
#[test]
fn explicit_range_caret_chooses_nearest_endpoint_across_both_sides_of_gap() {
    let path = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    for flip in [false, true] {
        let shape = TextShape::Path { path: path.clone(), start: 390.0, end: Some(790.0), flip, lower_half: false };
        for left in [20.0, 40.0] {
            let w = Warp::on_path_with_text_start(&shape, left).unwrap();
            let expected_at_1 = if (left - 1.0) < 21.0 { left } else { 380.0 };
            for (x, expected) in [(1.0, expected_at_1), (left - 1.0, left), (381.0, 380.0), (399.0, 380.0)] {
                let p = w.apply(x, 0.0);
                let actual = w.path_text_x_near_text(p.0, p.1, 380.0).unwrap();
                assert!((actual - expected).abs() < 1e-6, "flip={flip} left={left} x={x} actual={actual} expected={expected}");
            }
        }
    }
}

/// Where a placed glyph's text-space point (`x`, `y`) lands.
fn at(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// #19136: with `lower_half`, the second line of type on a closed path runs along the half
/// opposite the start, left to right and upright on screen, with its baseline on the path; the
/// first line keeps its place, and an open path or a single line is laid out as before.
#[test]
fn lower_half_puts_the_lines_after_the_first_upright_opposite_the_start() {
    let line = |baseline: f32, x0: f32, x1: f32| crate::layout::LineInfo {
        range: 0..0,
        baseline,
        x0,
        x1,
        ascent: 16.0,
        descent: 4.0,
        paragraph: 0,
        empty_caret_x: None,
    };
    let two = crate::TextLayout { lines: vec![line(0.0, -30.0, 30.0), line(24.0, -40.0, 40.0)], ..Default::default() };
    let one = crate::TextLayout { lines: vec![line(0.0, -30.0, 30.0)], ..Default::default() };
    let shape = |lower_half: bool, closed: bool, end: Option<f32>| {
        let mut path = ellipse();
        path.closed = closed;
        TextShape::Path { path, start: 0.0, end, flip: false, lower_half }
    };
    let frame = |w: &Warp, cx: f64, baseline: f64| match w.place_glyph_at(cx, baseline) {
        Placement::Frame(m) => m,
        other => panic!("cx {cx} baseline {baseline}: {other:?}"),
    };
    // The ellipse runs clockwise on screen from its top (100, 0); its bottom is (100, 120).
    let off = Warp::on_path_for_layout(&shape(false, true, None), &two).unwrap();
    let on = Warp::on_path_for_layout(&shape(true, true, None), &two).unwrap();
    for cx in [-20.0, 0.0, 20.0] {
        assert_eq!(frame(&on, cx, 0.0), frame(&off, cx, 0.0), "the first line stays where it was");
    }
    let before = at(frame(&off, 0.0, 24.0), 0.0, 24.0);
    assert!(before.1 < 60.0, "without the option the second line follows the first round the top: {before:?}");

    let m = frame(&on, 0.0, 24.0);
    let base = at(m, 0.0, 24.0);
    assert!((base.0 - 100.0).abs() < 1.0 && (base.1 - 120.0).abs() < 1.0, "centred on the bottom, baseline on the path: {base:?}");
    assert!(m[0] > 0.99 && m[3] > 0.99, "upright on screen: {m:?}");
    let (left, right) = (at(frame(&on, -20.0, 24.0), -20.0, 24.0), at(frame(&on, 20.0, 24.0), 20.0, 24.0));
    assert!(left.0 < base.0 && base.0 < right.0, "reads left to right: {left:?} {base:?} {right:?}");
    assert!(left.1 > 60.0 && right.1 > 60.0, "on the lower half: {left:?} {right:?}");
    // Carets and decorations go through `apply`: the same place as the glyph, and the top of
    // the second line (ascent 16 above its baseline) is still on the lower run, toward the centre.
    for cx in [-20.0, 0.0, 20.0] {
        let p = on.apply(cx, 24.0);
        let q = at(frame(&on, cx, 24.0), cx, 24.0);
        assert!((p.0 - q.0).hypot(p.1 - q.1) < 1e-9, "{p:?} {q:?}");
    }
    let top = on.apply_on_line(0.0, 8.0, 24.0);
    assert!(top.1 > 60.0 && top.1 < base.1, "the second line's top points into the ellipse: {top:?}");

    // An open path, or a single line, is laid out as before.
    let open_off = Warp::on_path_for_layout(&shape(false, false, None), &two).unwrap();
    let open_on = Warp::on_path_for_layout(&shape(true, false, None), &two).unwrap();
    assert_eq!(frame(&open_on, 0.0, 24.0), frame(&open_off, 0.0, 24.0));
    let single = Warp::on_path_for_layout(&shape(true, true, None), &one).unwrap();
    assert_eq!(frame(&single, 0.0, 0.0), frame(&off, 0.0, 0.0));

    // With an explicit range the lower line takes the stretch opposite the first line's: a
    // glyph mirrors the first line's glyph at the same place through the ellipse's centre.
    let ranged = Warp::on_path_for_layout(&shape(true, true, Some(60.0)), &two).unwrap();
    let upper = at(frame(&ranged, 45.0, 0.0), 45.0, 0.0);
    let lower = at(frame(&ranged, 15.0, 24.0), 15.0, 24.0);
    assert!((lower.0 - (200.0 - upper.0)).abs() < 1.0 && (lower.1 - (120.0 - upper.1)).abs() < 1.0, "{upper:?} {lower:?}");
    assert_eq!(ranged.place_glyph_at(70.0, 24.0), Placement::Hidden, "past the range end");
}

/// #19136: at ordinary leading the lines' boxes overlap, yet a caret, a selection or an underline of
/// each line stays on that line's run, and a click on the lower run lands in the lower lines.
#[test]
fn lower_half_marks_follow_their_line_when_the_boxes_overlap() {
    let line =
        |baseline: f32| crate::layout::LineInfo { range: 0..0, baseline, x0: -30.0, x1: 30.0, ascent: 20.0, descent: 6.0, paragraph: 0, empty_caret_x: None };
    let layout = crate::TextLayout { lines: vec![line(0.0), line(24.0), line(48.0)], ..Default::default() };
    let mut path = ellipse();
    path.closed = true;
    let shape = TextShape::Path { path, start: 0.0, end: None, flip: false, lower_half: true };
    let w = Warp::on_path_for_layout(&shape, &layout).unwrap();
    // The first line's bottom (y 6) and the second line's top (y 4) cross, but each stays on its own run.
    let (first_bottom, first_top) = (w.apply_on_line(0.0, 6.0, 0.0), w.apply_on_line(0.0, -20.0, 0.0));
    let (second_top, second_bottom) = (w.apply_on_line(0.0, 4.0, 24.0), w.apply_on_line(0.0, 30.0, 24.0));
    assert!(first_bottom.1 < 60.0 && first_top.1 < 60.0, "the first line is on the upper run: {first_bottom:?} {first_top:?}");
    assert!(second_top.1 > 60.0 && second_bottom.1 > 60.0, "the second line is on the lower run: {second_top:?} {second_bottom:?}");
    // A click lands at the same x on the line whose box it is in: a descender of the first line
    // on the inner side of the path, and the second line's descender and the whole third line
    // on the outer side of the lower run.
    for (y, index) in [(-10.0, 0), (4.0, 0), (14.0, 1), (27.0, 1), (40.0, 2), (51.0, 2)] {
        let baseline = f64::from(layout.lines[index].baseline);
        for cx in [-20.0, 10.0] {
            let p = w.apply_on_line(cx, y, baseline);
            let (offset, line) = w.path_hit_near_text(p.0, p.1, &layout).unwrap();
            assert!((offset - cx).abs() < 1.0, "x {cx} y {y}: {offset}");
            assert_eq!(line, Some(index), "x {cx} y {y}");
        }
    }
}

/// #19136: a second baseline not below the first leaves no lower run, so the setting does not
/// narrow the first line's window and hide glyphs of the other lines.
#[test]
fn lower_half_without_a_lower_baseline_changes_nothing() {
    let line = |baseline: f32, x0: f32, x1: f32| crate::layout::LineInfo {
        range: 0..0,
        baseline,
        x0,
        x1,
        ascent: 16.0,
        descent: 4.0,
        paragraph: 0,
        empty_caret_x: None,
    };
    let layout = crate::TextLayout { lines: vec![line(0.0, -10.0, 10.0), line(0.0, -40.0, 40.0)], ..Default::default() };
    let shape = |lower_half| {
        let mut path = ellipse();
        path.closed = true;
        TextShape::Path { path, start: 0.0, end: None, flip: false, lower_half }
    };
    let on = Warp::on_path_for_layout(&shape(true), &layout).unwrap();
    let off = Warp::on_path_for_layout(&shape(false), &layout).unwrap();
    for cx in [-35.0, 0.0, 35.0] {
        assert_eq!(on.place_glyph_at(cx, 0.0), off.place_glyph_at(cx, 0.0), "cx {cx}");
        assert!(matches!(on.place_glyph_at(cx, 0.0), Placement::Frame(_)), "cx {cx}");
    }
}
