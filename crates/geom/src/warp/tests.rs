use super::*;

const B: [f64; 4] = [10.0, 20.0, 110.0, 70.0];

/// The largest mismatch between the tangents on the two sides of any interior grid line.
fn tangent_defect(m: &BezierMesh) -> f64 {
    let nx = m.nx();
    let mut worst: f64 = 0.0;
    for a in 1..m.us.len() - 1 {
        let (hl, hr) = (m.us[a] - m.us[a - 1], m.us[a + 1] - m.us[a]);
        for j in 0..m.ny() {
            let (l, c, r) = (m.points[j * nx + 3 * a - 1], m.points[j * nx + 3 * a], m.points[j * nx + 3 * a + 1]);
            for k in 0..2 {
                worst = worst.max(((c[k] - l[k]) / hl - (r[k] - c[k]) / hr).abs());
            }
        }
    }
    for b in 1..m.vs.len() - 1 {
        let (hl, hr) = (m.vs[b] - m.vs[b - 1], m.vs[b + 1] - m.vs[b]);
        for i in 0..nx {
            let (l, c, r) = (m.points[(3 * b - 1) * nx + i], m.points[3 * b * nx + i], m.points[(3 * b + 1) * nx + i]);
            for k in 0..2 {
                worst = worst.max(((c[k] - l[k]) / hl - (r[k] - c[k]) / hr).abs());
            }
        }
    }
    worst
}

#[test]
fn dragging_an_anchor_or_handle_keeps_the_surface_smooth_across_the_lines() {
    let mut base = BezierMesh::identity([0.0, 0.0, 300.0, 300.0], 1, 1);
    for s in [0.3, 0.55, 0.9] {
        assert!(base.split_u(s));
        assert!(base.split_v(s));
    }
    let nx = base.nx();
    // Every kind of point on a grid line, interior and border: anchors, handles each way.
    for (i, j) in [(6, 6), (7, 6), (5, 6), (6, 7), (6, 5), (3, 9), (9, 3), (0, 6), (6, 0), (4, 3), (3, 4), (12, 12)] {
        let mut m = base.clone();
        m.drag_point(&base.points, j * nx + i, [23.0, -31.0]);
        assert_eq!(m.points[j * nx + i], [base.points[j * nx + i][0] + 23.0, base.points[j * nx + i][1] - 31.0], "({i}, {j}) lands on the pointer");
        assert!(tangent_defect(&m) < 1e-6, "({i}, {j}): {}", tangent_defect(&m));
    }
}

/// Fraction of the surface where the map folds over itself (its Jacobian is not positive).
fn fold_fraction(m: &BezierMesh) -> f64 {
    let (n, h) = (80, 1e-4);
    let mut bad = 0;
    for j in 0..n {
        for i in 0..n {
            let (s, t) = ((i as f64 + 0.5) / n as f64, (j as f64 + 0.5) / n as f64);
            let q = m.eval(s, t);
            let (qs, qt) = (m.eval(s + h, t), m.eval(s, t + h));
            if (qs[0] - q[0]) * (qt[1] - q[1]) - (qt[0] - q[0]) * (qs[1] - q[1]) <= 0.0 {
                bad += 1;
            }
        }
    }
    bad as f64 / (n * n) as f64
}

#[test]
fn a_pull_within_a_quarter_cell_never_folds_the_surface() {
    // 75 px cells: dragging a quarter of a cell, any direction, anywhere in the grid must not tear the picture.
    let base = BezierMesh::identity([0.0, 0.0, 300.0, 300.0], 4, 4);
    for (s, t) in [(0.42, 0.42), (0.75, 0.2), (0.2, 0.2), (0.5, 0.5), (0.85, 0.7), (0.3, 0.7)] {
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (0.7, 0.7), (-0.7, 0.7)] {
            let mut m = base.clone();
            m.pull(&base.points, s, t, [dx * 19.0, dy * 19.0]);
            assert_eq!(fold_fraction(&m), 0.0, "({s}, {t}) by ({dx}, {dy}) quarter cells");
        }
    }
}

#[test]
fn a_pull_in_the_middle_leaves_the_border_where_it_is() {
    let mut base = BezierMesh::identity([0.0, 0.0, 600.0, 800.0], 1, 1);
    for s in [0.33, 0.66] {
        assert!(base.split_u(s));
    }
    assert!(base.split_v(0.5));
    let (nx, ny) = (base.nx(), base.ny());
    let on_border = |i: usize, j: usize| i == 0 || j == 0 || i == nx - 1 || j == ny - 1;
    let mut m = base.clone();
    m.pull(&base.points, 0.5, 0.5, [-180.0, 40.0]);
    for j in 0..ny {
        for i in 0..nx {
            if on_border(i, j) {
                let (a, b) = (m.points[j * nx + i], base.points[j * nx + i]);
                assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6, "border point ({i}, {j}) moved");
            }
        }
    }
    // The pull itself still lands exactly.
    let (before, after) = (base.eval(0.5, 0.5), m.eval(0.5, 0.5));
    assert!((after[0] - before[0] + 180.0).abs() < 1e-4 && (after[1] - before[1] - 40.0).abs() < 1e-4);
}

#[test]
fn a_pull_anywhere_away_from_the_border_never_moves_the_border() {
    // The default one-patch grid and a cut one; grabs all over, none within 12% of an edge.
    let one = BezierMesh::identity([0.0, 0.0, 600.0, 800.0], 1, 1);
    let mut cut = one.clone();
    assert!(cut.split_u(0.4) && cut.split_u(0.7) && cut.split_v(0.35) && cut.split_v(0.8));
    for base in [one, cut] {
        let (nx, ny) = (base.nx(), base.ny());
        for (s, t) in [(0.5, 0.5), (0.2, 0.5), (0.8, 0.3), (0.3, 0.85), (0.14, 0.14), (0.86, 0.5)] {
            for d in [[-400.0, 0.0], [250.0, -90.0], [0.0, 300.0]] {
                let mut m = base.clone();
                m.pull(&base.points, s, t, d);
                for j in 0..ny {
                    for i in 0..nx {
                        if i == 0 || j == 0 || i == nx - 1 || j == ny - 1 {
                            let (a, b) = (m.points[j * nx + i], base.points[j * nx + i]);
                            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6, "({s}, {t}) by {d:?} moved border point ({i}, {j})");
                        }
                    }
                }
                let (before, after) = (base.eval(s, t), m.eval(s, t));
                assert!((after[0] - before[0] - d[0]).abs() < 1e-3 && (after[1] - before[1] - d[1]).abs() < 1e-3, "({s}, {t}) by {d:?}: {after:?}");
            }
        }
    }
}

#[test]
fn pulling_on_the_border_bows_it_and_leaves_the_corners_put() {
    // A one-patch grid, grabbed on the middle of its right edge and pulled 170 px out.
    let base = BezierMesh::identity([0.0, 0.0, 800.0, 1200.0], 1, 1);
    let mut m = base.clone();
    m.pull(&base.points, 1.0, 0.5, [170.0, 0.0]);
    let at = m.eval(1.0, 0.5);
    assert!((at[0] - 970.0).abs() < 1e-3 && (at[1] - 600.0).abs() < 1e-3, "{at:?}");
    for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let (a, b) = (m.eval(s, t), base.eval(s, t));
        assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6, "corner ({s}, {t}) moved");
    }
    // The other three edges did not move.
    for k in 0..=10 {
        let u = k as f64 / 10.0;
        for (s, t) in [(0.0, u), (u, 0.0), (u, 1.0)] {
            let (a, b) = (m.eval(s, t), base.eval(s, t));
            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6, "edge point ({s}, {t}) moved");
        }
    }
    // Only the right edge's two handles carry the pull.
    let nx = base.nx();
    let moved: Vec<usize> = (0..m.points.len()).filter(|k| m.points[*k] != base.points[*k]).collect();
    assert_eq!(moved, vec![nx + 3, 2 * nx + 3], "{moved:?}");
    assert_eq!(fold_fraction(&m), 0.0);
}

#[test]
fn pull_keeps_the_surface_smooth_across_the_grid_lines() {
    // A grid cut unevenly both ways, then pulled hard inside one cell and then another.
    let mut base = BezierMesh::identity([0.0, 0.0, 300.0, 300.0], 1, 1);
    for s in [0.3, 0.55, 0.9] {
        assert!(base.split_u(s));
        assert!(base.split_v(s));
    }
    assert!(tangent_defect(&base) < 1e-9, "cuts are exact");
    for (s, t, d) in [(0.42, 0.42, [60.0, -35.0]), (0.75, 0.2, [-40.0, 50.0]), (0.1, 0.95, [30.0, 30.0])] {
        let mut m = base.clone();
        m.pull(&base.points, s, t, d);
        assert!(tangent_defect(&m) < 1e-6, "({s}, {t}): {}", tangent_defect(&m));
        let before = base.eval(s, t);
        let after = m.eval(s, t);
        assert!((after[0] - before[0] - d[0]).abs() < 1e-4 && (after[1] - before[1] - d[1]).abs() < 1e-4, "{after:?}");
    }
}

#[test]
fn pull_moves_the_grabbed_surface_point_exactly_and_stays_local() {
    let base = BezierMesh::identity(B, 3, 2);
    for (s, t) in [(0.5, 0.5), (0.1, 0.9), (0.4, 0.25), (0.0, 0.5), (1.0, 0.3)] {
        let mut m = base.clone();
        let before = base.eval(s, t);
        m.pull(&base.points, s, t, [7.0, -4.5]);
        let after = m.eval(s, t);
        assert!((after[0] - before[0] - 7.0).abs() < 1e-4 && (after[1] - before[1] + 4.5).abs() < 1e-4, "({s}, {t}): {after:?}");
    }
    // The pull stays near the grabbed patch: the far end of the grid does not move.
    let mut m = base.clone();
    m.pull(&base.points, 0.1, 0.25, [5.0, 5.0]);
    let nx = base.nx();
    let moved = |k: usize| (m.points[k][0] - base.points[k][0]).abs() > 1e-6 || (m.points[k][1] - base.points[k][1]).abs() > 1e-6;
    assert!((0..base.ny()).all(|j| !moved(j * nx + nx - 1)), "last column stays put");
    assert!((0..nx).any(moved), "something moved");
    // Pulling again from the same base replaces the pull (a drag is not cumulative).
    m.pull(&base.points, 0.5, 0.25, [0.0, 0.0]);
    assert!(m.points.iter().zip(&base.points).all(|(a, b)| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9));
}

fn close(a: (f64, f64), b: (f64, f64), eps: f64) -> bool {
    (a.0 - b.0).abs() < eps && (a.1 - b.1).abs() < eps
}

/// #9701: a click on warped type finds the glyph drawn under it, so `unapply` takes a drawn point back to the
/// point of the box drawn there.
#[test]
fn unapply_takes_a_warped_point_back_to_where_it_came_from() {
    for (style, bend) in [(WarpStyle::Arc, 100.0), (WarpStyle::Arc, -60.0), (WarpStyle::Flag, 50.0), (WarpStyle::Bulge, 40.0)] {
        let w = StyleWarp::new(style, bend, 0.0, 0.0, false, B).unwrap();
        for p in [(15.0, 25.0), (60.0, 45.0), (105.0, 30.0), (95.0, 65.0)] {
            let (x, y) = w.apply(p.0, p.1);
            assert!(close(w.unapply(x, y), p, 1e-3), "{style:?} {bend}: {p:?} came back as {:?}", w.unapply(x, y));
        }
    }
}

/// The same with vertical distortion, where a root search that clamps loses the point.
#[test]
fn unapply_inverts_warps_with_distortion() {
    for style in WarpStyle::PRESETS {
        for (bend, vd) in [(-50.0, -60.0), (30.0, -60.0), (100.0, -60.0), (100.0, 0.0), (30.0, 0.0)] {
            let Some(w) = StyleWarp::new(style, bend, 0.0, vd, false, B) else { continue };
            for i in 0..=8 {
                for j in 0..=4 {
                    let p = (B[0] + (B[2] - B[0]) * f64::from(i) / 8.0, B[1] + (B[3] - B[1]) * f64::from(j) / 4.0);
                    let drawn = w.apply(p.0, p.1);
                    let back = w.unapply(drawn.0, drawn.1);
                    let again = w.apply(back.0, back.1);
                    let off = (again.0 - drawn.0).hypot(again.1 - drawn.1);
                    assert!(off < 0.05, "{style:?} {bend} {vd}: {p:?} drawn at {drawn:?} is {off} off after unapply");
                }
            }
        }
    }
}

/// A point off the warped box maps to a point of the box no farther than any other the warp draws.
#[test]
fn unapply_finds_the_nearest_point_off_the_box() {
    let w = StyleWarp::new(WarpStyle::Flag, 50.0, 0.0, 0.0, false, B).unwrap();
    for p in [(170.0, -20.0), (-30.0, 90.0), (60.0, -40.0), (60.0, 120.0), (140.0, 45.0)] {
        let back = w.unapply(p.0, p.1);
        let got = w.apply(back.0, back.1);
        let dist = |q: (f64, f64)| (q.0 - p.0).hypot(q.1 - p.1);
        let mut brute = f64::MAX;
        for i in 0..=100 {
            for j in 0..=100 {
                let q = w.apply(B[0] + (B[2] - B[0]) * f64::from(i) / 100.0, B[1] + (B[3] - B[1]) * f64::from(j) / 100.0);
                brute = brute.min(dist(q));
            }
        }
        assert!(dist(got) < brute + 0.5, "{p:?}: unapply reaches {} away, the nearest point of the surface is {brute}", dist(got));
    }
}

#[test]
fn styles_parse_and_round_trip_names() {
    for s in WarpStyle::all() {
        assert_eq!(WarpStyle::parse(s.id()), Some(s));
        assert_eq!(WarpStyle::parse(s.psd_name()), Some(s));
        assert_eq!(WarpStyle::parse(s.label()), Some(s), "{s:?}");
    }
    assert_eq!(WarpStyle::parse("spiral"), None);
}

#[test]
fn presets_at_bend_zero_are_identity() {
    for s in WarpStyle::PRESETS {
        let w = Warp::preset(s, 0.0, B);
        assert!(w.is_identity());
        assert_eq!(w.map(33.0, 44.0), (33.0, 44.0));
    }
}

#[test]
fn identity_mesh_is_exact_and_fit_reproduces_affine() {
    let m = BezierMesh::identity(B, 1, 1);
    assert_eq!((m.nx(), m.ny()), (4, 4));
    let w = Warp::custom(m, B);
    assert!(w.is_identity());
    assert!(close(w.map(37.5, 61.25), (37.5, 61.25), 1e-9));
    // Affine maps fit exactly.
    let f = |s: f64, t: f64| [3.0 + 2.0 * s - t, 1.0 + 0.5 * s + 4.0 * t];
    let m = BezierMesh::fit(&f, vec![0.0, 1.0], vec![0.0, 0.4, 1.0]);
    for (s, t) in [(0.1, 0.9), (0.5, 0.2), (0.77, 0.41)] {
        let p = m.eval(s, t);
        let e = f(s, t);
        assert!((p[0] - e[0]).abs() < 1e-9 && (p[1] - e[1]).abs() < 1e-9);
    }
}

#[test]
fn remove_split_u_rejects_out_of_range_indices() {
    let original = BezierMesh::identity(B, 2, 3);
    for k in [0, original.us.len() - 1, original.us.len(), usize::MAX - 1, usize::MAX] {
        let mut mesh = original.clone();
        assert!(!mesh.remove_split_u(k), "index {k}");
        assert_eq!(mesh, original, "index {k} must leave the mesh unchanged");
    }
}

#[test]
fn remove_split_v_rejects_out_of_range_indices() {
    let original = BezierMesh::identity(B, 2, 3);
    for k in [0, original.vs.len() - 1, original.vs.len(), usize::MAX - 1, usize::MAX] {
        let mut mesh = original.clone();
        assert!(!mesh.remove_split_v(k), "index {k}");
        assert_eq!(mesh, original, "index {k} must leave the mesh unchanged");
    }
}

#[test]
fn splits_are_exact_and_removable() {
    let mut m = BezierMesh::identity(B, 1, 1);
    // Bend it: move an inner control point.
    m.points[5] = [50.0, 10.0];
    let before: Vec<[f64; 2]> = (0..=10).flat_map(|j| (0..=10).map(move |i| (i, j))).map(|(i, j)| m.eval(i as f64 / 10.0, j as f64 / 10.0)).collect();
    let orig = m.clone();
    assert!(m.split_u(0.3));
    assert!(m.split_v(0.6));
    assert!(!m.split_u(0.3), "existing boundary");
    assert_eq!((m.nx(), m.ny()), (7, 7));
    assert!(m.is_valid());
    let after: Vec<[f64; 2]> = (0..=10).flat_map(|j| (0..=10).map(move |i| (i, j))).map(|(i, j)| m.eval(i as f64 / 10.0, j as f64 / 10.0)).collect();
    for (a, b) in before.iter().zip(&after) {
        assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    }
    let (ls, lt) = m.param_at(m.eval(0.42, 0.77));
    assert!((ls - 0.42).abs() < 1e-6 && (lt - 0.77).abs() < 1e-6, "{ls},{lt}");
    assert!(m.remove_split_u(1));
    assert!(m.remove_split_v(1));
    assert_eq!(m.us, orig.us);
    for (a, b) in m.points.iter().zip(&orig.points) {
        assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    }
}

const SQUARE: [f64; 4] = [128.0, 128.0, 384.0, 384.0];
const WIDE: [f64; 4] = [128.0, 208.0, 384.0, 304.0];
const TALL: [f64; 4] = [208.0, 128.0, 304.0, 384.0];

/// Photoshop 27.11, measured: a 256 px grid image whose colours encode each pixel's own
/// position, warped in a 512 px document over the box (128, 128)–(384, 384). Each pair is a
/// source point and where Photoshop put it.
#[test]
fn presets_match_photoshop() {
    type Case = (WarpStyle, f64, f64, f64, bool, [([f64; 2], [f64; 2]); 3]);
    let cases: [Case; 9] = [
        (WarpStyle::Arc, 50.0, 0.0, 0.0, false, [([272.5, 155.5], [296.5, 104.5]), ([331.5, 182.5], [424.5, 168.5]), ([259.5, 157.5], [264.5, 104.5])]),
        (WarpStyle::Arc, -100.0, 0.0, 0.0, false, [([277.5, 354.5], [344.5, 472.5]), ([140.5, 218.5], [40.5, 168.5]), ([172.5, 237.5], [56.5, 264.5])]),
        (WarpStyle::Flag, 50.0, 0.0, 0.0, false, [([136.5, 143.5], [136.5, 120.5]), ([136.5, 159.5], [136.5, 136.5]), ([136.5, 175.5], [136.5, 152.5])]),
        (WarpStyle::Twist, -50.0, 0.0, 0.0, false, [([148.5, 205.5], [152.5, 216.5]), ([197.5, 212.5], [200.5, 232.5]), ([134.5, 212.5], [136.5, 216.5])]),
        (WarpStyle::ShellLower, 50.0, 0.0, 0.0, false, [([248.5, 136.5], [248.5, 136.5]), ([264.5, 136.5], [264.5, 136.5]), ([232.5, 136.5], [232.5, 136.5])]),
        (WarpStyle::Fish, -100.0, 0.0, 0.0, false, [([296.5, 355.5], [296.5, 440.5]), ([344.5, 298.5], [344.5, 344.5]), ([328.5, 356.5], [328.5, 472.5])]),
        (WarpStyle::Bulge, 50.0, 50.0, 0.0, false, [([293.5, 147.5], [296.5, 88.5]), ([293.5, 375.5], [296.5, 440.5]), ([340.5, 281.5], [344.5, 296.5])]),
        (WarpStyle::Arc, 50.0, 0.0, -50.0, false, [([181.5, 350.5], [184.5, 328.5]), ([291.5, 372.5], [280.5, 344.5]), ([232.5, 349.5], [232.5, 312.5])]),
        (WarpStyle::Arc, 50.0, 0.0, 0.0, true, [([155.5, 272.5], [104.5, 296.5]), ([182.5, 331.5], [168.5, 424.5]), ([157.5, 259.5], [104.5, 264.5])]),
    ];
    // Wide (256 × 96 at 128, 208) and tall (96 × 256 at 208, 128) boxes, and a vertical warp
    // with distortion.
    type Boxed = (WarpStyle, f64, f64, f64, bool, [f64; 4], [([f64; 2], [f64; 2]); 2]);
    let boxed: [Boxed; 6] = [
        (WarpStyle::Arc, 50.0, 0.0, 0.0, false, WIDE, [([144.5, 269.6], [120.5, 264.5]), ([271.5, 220.42], [280.5, 168.5])]),
        (WarpStyle::Bulge, 50.0, 0.0, 0.0, false, TALL, [([249.11, 374.5], [248.5, 392.5]), ([249.11, 360.5], [248.5, 376.5])]),
        (WarpStyle::Flag, 50.0, 0.0, 0.0, true, WIDE, [([137.5, 296.42], [184.5, 296.5]), ([153.5, 296.42], [200.5, 296.5])]),
        (WarpStyle::Rise, 50.0, 0.0, 0.0, true, TALL, [([250.97, 152.5], [344.5, 152.5]), ([301.26, 264.5], [344.5, 264.5])]),
        (WarpStyle::Bulge, 60.0, 20.0, -10.0, false, WIDE, [([208.5, 224.15], [200.5, 184.5]), ([219.5, 277.42], [216.5, 296.5])]),
        (WarpStyle::Arc, 50.0, 30.0, 0.0, true, SQUARE, [([331.5, 327.5], [296.5, 360.5]), ([318.5, 240.5], [264.5, 232.5])]),
    ];
    let all = cases.iter().map(|c| (c.0, c.1, c.2, c.3, c.4, SQUARE, c.5.to_vec())).chain(boxed.iter().map(|c| (c.0, c.1, c.2, c.3, c.4, c.5, c.6.to_vec())));
    for (style, bend, hd, vd, vertical, bounds, pairs) in all {
        let w = Warp { h_distort: hd, v_distort: vd, vertical, ..Warp::preset(style, bend, bounds) };
        for (src, want) in pairs {
            let got = w.map(src[0], src[1]);
            let d = (got.0 - want[0]).hypot(got.1 - want[1]);
            assert!(d < 1.5, "{style:?} {bend} h{hd} v{vd} vertical {vertical} {bounds:?}: {src:?} -> {got:?}, Photoshop {want:?}");
        }
    }
}

#[test]
fn preset_fits_closely_as_mesh_and_affine_composes() {
    let w = Warp::preset(WarpStyle::Bulge, 40.0, B);
    let m = Warp::custom(w.to_mesh(4, 4), B);
    for (x, y) in [(20.0, 30.0), (60.0, 45.0), (100.0, 65.0)] {
        assert!(close(w.map(x, y), m.map(x, y), 0.5), "{:?} vs {:?}", w.map(x, y), m.map(x, y));
    }
    let t = Warp::custom(BezierMesh::identity(B, 1, 1), B).then_affine([1.0, 0.0, 0.0, 1.0, 5.0, -2.0]);
    assert!(close(t.map(50.0, 50.0), (55.0, 48.0), 1e-9));
    let ob = Warp::none(B).output_bounds();
    assert!((ob[0] - 10.0).abs() < 1e-9 && (ob[3] - 70.0).abs() < 1e-9);
}

/// A cylinder over a 1000 × 1000 source like #4112's: silhouettes at x 100 and 900, edges at
/// y 200 (top) and 800 (bottom), ellipses 0.3 deep, half wrapped round.
const CYL: [f64; 7] = [100.0, 800.0, 900.0, 200.0, 0.3, 0.3, 0.5];

#[test]
fn cylinder_style_is_read_and_named_but_not_a_bend_preset() {
    for s in ["cylinder", "warpCylinder", "Cylinder"] {
        assert_eq!(WarpStyle::parse(s), Some(WarpStyle::Cylinder), "{s}");
    }
    assert_eq!(WarpStyle::Cylinder.psd_name(), "warpCylinder");
    assert_eq!(WarpStyle::Cylinder.id(), "cylinder");
    assert!(!WarpStyle::Cylinder.is_preset());
    assert!(StyleWarp::new(WarpStyle::Cylinder, 50.0, 0.0, 0.0, false, B).is_none());
    // The Warp menus list what they can edit.
    assert!(WarpStyle::all().all(|s| s != WarpStyle::Cylinder));
    assert_eq!(WarpStyle::all().filter(|s| s.is_preset()).count(), 15);
}

#[test]
fn cylinder_values_that_describe_no_cylinder_are_refused() {
    assert!(cylinder_mesh(&CYL[..6]).is_none(), "six values");
    assert!(cylinder_mesh(&[CYL.as_slice(), &[0.0]].concat()).is_none(), "eight values");
    for i in 0..7 {
        for bad in [f64::NAN, f64::INFINITY] {
            let mut v = CYL;
            v[i] = bad;
            assert!(cylinder_mesh(&v).is_none(), "value {i} = {bad}");
        }
    }
    let mut v = CYL;
    v[2] = v[0];
    assert!(Warp::cylinder(&v, [0.0, 0.0, 1000.0, 1000.0]).is_none(), "no width");
    v[2] = 50.0;
    assert!(Warp::cylinder(&v, [0.0, 0.0, 1000.0, 1000.0]).is_none(), "right silhouette left of the left one");
}

#[test]
fn cylinder_wraps_the_contents_between_its_silhouettes() {
    let w = Warp::cylinder(&CYL, [0.0, 0.0, 1000.0, 1000.0]).unwrap();
    assert_eq!(w.style, WarpStyle::Cylinder);
    assert_eq!(w.values, CYL);
    assert!(!w.is_identity());
    let m = w.mesh.as_ref().unwrap();
    assert_eq!((m.nx(), m.ny()), (13, 4));
    let [ul, ..] = cylinder_shape(0.5);
    assert!((m.us[1] - ul).abs() < 1e-12 && (m.us[3] - (1.0 - ul)).abs() < 1e-12);
    // The middle of the contents is at the front: centred, on the ellipses' near side.
    assert!(close(w.map(500.0, 0.0), (500.0, 200.0 + 0.3 * 400.0), 1e-9));
    assert!(close(w.map(500.0, 1000.0), (500.0, 800.0 + 0.3 * 400.0), 1e-9));
    // What wraps round the back lies on the silhouettes, at the edges' ends.
    for x in [0.0, ul * 500.0, ul * 1000.0] {
        assert!(close(w.map(x, 0.0), (100.0, 200.0), 1e-9), "{x}");
        assert!(close(w.map(1000.0 - x, 1000.0), (900.0, 800.0), 1e-9), "{x}");
    }
    // Across the front x only grows, and the two halves mirror each other.
    let mut last = f64::MIN;
    for i in 0..=200 {
        let x = 1000.0 * (ul + (1.0 - 2.0 * ul) * f64::from(i) / 200.0);
        let (px, py) = w.map(x, 400.0);
        assert!(px >= last - 1e-9, "x {x}");
        last = px;
        let (qx, qy) = w.map(1000.0 - x, 400.0);
        assert!(close((px - 500.0, py), (500.0 - qx, qy), 1e-9), "x {x}");
    }
    // Every point stays inside the control-point box the placement frames.
    let cb = m.control_bounds();
    let ob = w.output_bounds();
    assert!(ob[0] >= cb[0] - 1e-9 && ob[1] >= cb[1] - 1e-9 && ob[2] <= cb[2] + 1e-9 && ob[3] <= cb[3] + 1e-9);
    assert!((cb[0] - 100.0).abs() < 1e-9 && (cb[2] - 900.0).abs() < 1e-9);
    // The box's bottom is the lower ellipse's deepest control point (`my` > 1).
    assert!((cb[3] - (800.0 + 0.3 * 400.0 * cylinder_shape(0.5)[3])).abs() < 1e-9);
    assert_eq!(w.to_mesh(4, 4), *m, "a cylinder is its own mesh");
}

#[test]
fn cylinder_shape_follows_the_measured_rows() {
    assert_eq!(cylinder_shape(0.0), CYLINDER_SHAPE[0]);
    assert_eq!(cylinder_shape(1.0), CYLINDER_SHAPE[40]);
    assert_eq!(cylinder_shape(-3.0), CYLINDER_SHAPE[0]);
    assert_eq!(cylinder_shape(7.0), CYLINDER_SHAPE[40]);
    assert_eq!(cylinder_shape(f64::NAN), CYLINDER_SHAPE[0]);
    let mid = cylinder_shape(0.0125);
    for k in 0..4 {
        assert!((mid[k] - (CYLINDER_SHAPE[0][k] + CYLINDER_SHAPE[1][k]) / 2.0).abs() < 1e-12);
    }
    // The more it wraps, the less of the contents is on the back.
    assert!(CYLINDER_SHAPE.windows(2).all(|r| r[1][0] < r[0][0]));
}

#[test]
fn is_identity_rejects_malformed_custom_mesh_without_allocating() {
    let us: Vec<f64> = (0..=1000).map(|i| i as f64 / 1000.0).collect();
    let vs: Vec<f64> = (0..=1000).map(|i| i as f64 / 1000.0).collect();
    let malformed = BezierMesh { us, vs, points: Vec::new() };
    assert!(!malformed.is_valid());
    let w = Warp::custom(malformed.clone(), B);
    assert!(!w.is_identity());
    assert_eq!(malformed.eval(0.5, 0.5), [0.0, 0.0]);
}

#[test]
fn locate_binary_search_matches_linear_scan() {
    let knots = [0.0, 0.1, 0.25, 0.5, 0.85, 1.0];
    let linear = |s: f64| {
        let n = knots.len() - 1;
        let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
        let mut i = 0;
        while i + 1 < n && s > knots[i + 1] {
            i += 1;
        }
        let w = knots[i + 1] - knots[i];
        (i, if w > 0.0 { (s - knots[i]) / w } else { 0.0 })
    };
    for k in -10..=110 {
        let s = k as f64 / 100.0;
        assert_eq!(BezierMesh::locate(&knots, s), linear(s), "s={s}");
    }
    for &s in &knots {
        assert_eq!(BezierMesh::locate(&knots, s), linear(s), "knot={s}");
    }
    assert_eq!(BezierMesh::locate(&knots, f64::NAN), linear(f64::NAN));
}

#[test]
fn split_edits_reject_incomplete_mesh_without_changes() {
    for vertical in [false, true] {
        for remove in [false, true] {
            let mut mesh = BezierMesh::identity(B, 2, 2);
            mesh.points.pop();
            let before = mesh.clone();
            let accepted = match (vertical, remove) {
                (false, false) => mesh.split_u(0.25),
                (true, false) => mesh.split_v(0.25),
                (false, true) => mesh.remove_split_u(1),
                (true, true) => mesh.remove_split_v(1),
            };
            assert!(!accepted);
            assert_eq!(mesh, before);
        }
    }
}

#[test]
fn pulling_malformed_mesh_leaves_it_unchanged() {
    let empty = BezierMesh { us: Vec::new(), vs: Vec::new(), points: Vec::new() };
    let mut incomplete = BezierMesh::identity(B, 2, 2);
    incomplete.points.truncate(1);
    for mut mesh in [empty, incomplete] {
        let before = mesh.clone();
        mesh.pull(&before.points, 0.5, 0.5, [5.0, -3.0]);
        assert_eq!(mesh, before);
    }
}

#[test]
fn dragging_point_on_incomplete_mesh_leaves_it_unchanged() {
    let mut mesh = BezierMesh::identity(B, 2, 2);
    mesh.points.truncate(1);
    let before = mesh.clone();
    mesh.drag_point(&before.points, 0, [5.0, -3.0]);
    assert_eq!(mesh, before);
}

#[test]
fn split_rejects_patch_limit_without_invalidating_mesh() {
    for vertical in [false, true] {
        let mut mesh = if vertical { BezierMesh::identity(B, 1, 64) } else { BezierMesh::identity(B, 64, 1) };
        assert!(mesh.is_valid());
        let before = mesh.clone();
        let accepted = if vertical { mesh.split_v(0.5 / 64.0) } else { mesh.split_u(0.5 / 64.0) };
        assert!(!accepted, "must reject a 65th patch on axis {vertical}");
        assert!(mesh.is_valid());
        assert_eq!(mesh, before);
    }
}

#[test]
fn split_can_reach_patch_limit_and_still_edit_other_axis() {
    let mut mesh = BezierMesh::identity(B, 63, 63);
    assert!(mesh.split_u(0.5 / 63.0));
    assert!(mesh.is_valid());
    assert!(mesh.split_v(0.5 / 63.0));
    assert!(mesh.is_valid());
    assert_eq!((mesh.us.len(), mesh.vs.len()), (65, 65));
    assert!(mesh.remove_split_u(1));
    assert!(mesh.split_u(0.5 / 63.0));
    assert!(mesh.is_valid());
}

#[test]
fn pulling_with_non_finite_coordinates_preserves_mesh() {
    let before = BezierMesh::identity(B, 2, 2);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (s, t) in [(bad, 0.5), (0.5, bad)] {
            let mut mesh = before.clone();
            mesh.pull(&before.points, s, t, [5.0, -3.0]);
            assert!(mesh.is_valid(), "coordinates ({s}, {t}) corrupted the mesh");
            assert_eq!(mesh, before);
        }
    }
}

#[test]
fn dragging_with_non_finite_base_points_preserves_mesh() {
    let before = BezierMesh::identity(B, 2, 2);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for component in 0..2 {
            let mut base = before.points.clone();
            base[0][component] = bad;
            for surface in [false, true] {
                let mut mesh = before.clone();
                if surface {
                    mesh.pull(&base, 0.5, 0.5, [5.0, -3.0]);
                } else {
                    mesh.drag_point(&base, 0, [5.0, -3.0]);
                }
                assert!(mesh.is_valid(), "base {bad}, component {component}, surface {surface} corrupted the mesh");
                assert_eq!(mesh, before);
            }
        }
    }
}

#[test]
fn overflowing_point_drag_preserves_previous_state_and_allows_next_drag() {
    let mut base = BezierMesh::identity(B, 2, 2);
    base.points[0][0] = f64::MAX;
    assert!(base.is_valid());
    let mut mesh = base.clone();
    mesh.drag_point(&base.points, 0, [0.0, 2.0]);
    let before_overflow = mesh.clone();
    mesh.drag_point(&base.points, 0, [f64::MAX, 0.0]);
    assert!(mesh.is_valid(), "a finite displacement overflowed a control point");
    assert_eq!(mesh, before_overflow);
    mesh.drag_point(&base.points, 0, [0.0, 0.0]);
    assert_eq!(mesh, base);
}

#[test]
fn overflowing_surface_drag_preserves_previous_state_and_allows_next_drag() {
    let base = BezierMesh::identity(B, 2, 2);
    let mut mesh = base.clone();
    mesh.pull(&base.points, 0.3, 0.4, [2.0, -1.0]);
    let before_overflow = mesh.clone();
    mesh.pull(&base.points, 0.3, 0.4, [f64::MAX, f64::MAX]);
    assert!(mesh.is_valid(), "finite displacement overflowed surface fitting");
    assert_eq!(mesh, before_overflow);
    mesh.pull(&base.points, 0.3, 0.4, [2.0, -1.0]);
    assert_eq!(mesh, before_overflow);
}

#[test]
fn splitting_extreme_finite_control_points_keeps_mesh_valid_and_shape() {
    for vertical in [false, true] {
        for split in [0.25, 0.5, 0.75] {
            let mut mesh = BezierMesh::identity(B, 1, 1);
            for j in 0..4 {
                for i in 0..4 {
                    let k = if vertical { j } else { i };
                    mesh.points[j * 4 + i][usize::from(vertical)] = if k == 0 || k == 3 { -f64::MAX } else { f64::MAX };
                }
            }
            assert!(mesh.is_valid());
            let before = mesh.clone();
            assert!(if vertical { mesh.split_v(split) } else { mesh.split_u(split) });
            assert!(mesh.is_valid(), "split {split} on axis {vertical} produced non-finite points");
            for (s, t) in [(0.1, 0.3), (0.5, 0.5), (0.8, 0.9)] {
                let a = before.eval(s, t);
                let b = mesh.eval(s, t);
                for component in 0..2 {
                    let scale = if component == usize::from(vertical) { f64::MAX } else { 1.0 };
                    assert!((a[component] / scale - b[component] / scale).abs() < 1e-12);
                }
            }
        }
    }
}

#[test]
fn removing_split_with_unrepresentable_handles_preserves_mesh() {
    for vertical in [false, true] {
        let mut mesh = BezierMesh::identity(B, 2, 2);
        let nx = mesh.nx();
        for j in 0..mesh.ny() {
            for i in 0..nx {
                let k = if vertical { j } else { i };
                mesh.points[j * nx + i][usize::from(vertical)] = match k {
                    0 => f64::MAX,
                    1 => -f64::MAX,
                    _ => 0.0,
                };
            }
        }
        assert!(mesh.is_valid());
        let before = mesh.clone();
        let accepted = if vertical { mesh.remove_split_v(1) } else { mesh.remove_split_u(1) };
        assert!(!accepted, "axis {vertical} accepted non-finite extrapolated handles");
        assert!(mesh.is_valid());
        assert_eq!(mesh, before);
    }
}

#[test]
fn removing_tiny_split_preserves_mesh_when_extrapolation_overflows() {
    for vertical in [false, true] {
        let mut mesh = if vertical { BezierMesh::identity(B, 1, 3) } else { BezierMesh::identity(B, 3, 1) };
        let knots = if vertical { &mut mesh.vs } else { &mut mesh.us };
        *knots = vec![0.0, f64::MIN_POSITIVE / 16.0, 0.5, 1.0];
        assert!(mesh.is_valid());
        let before = mesh.clone();
        let accepted = if vertical { mesh.remove_split_v(1) } else { mesh.remove_split_u(1) };
        assert!(!accepted);
        assert!(mesh.is_valid());
        assert_eq!(mesh, before);
    }
}

#[test]
fn inverse_mapping_refines_points_near_right_and_bottom_edges() {
    let mesh = BezierMesh::identity(B, 1, 1);
    for (s, t) in [(0.99, 0.347), (0.382, 0.99), (0.999, 0.999), (1.0, 0.347), (0.382, 1.0), (0.001, 0.001)] {
        let (u, v) = mesh.param_at(mesh.eval(s, t));
        assert!((u - s).abs() < 1e-8 && (v - t).abs() < 1e-8, "({s}, {t}) mapped back to ({u}, {v})");
    }
}

#[test]
fn inverse_mapping_refines_curved_mesh_near_edges() {
    let mut mesh = BezierMesh::identity(B, 1, 1);
    mesh.points[5] = [25.0, 28.0];
    mesh.points[6] = [95.0, 32.0];
    for (s, t) in [(0.999, 0.347), (0.382, 0.999), (0.999, 0.999), (1.0, 0.347), (0.382, 1.0)] {
        let (u, v) = mesh.param_at(mesh.eval(s, t));
        assert!((u - s).abs() < 1e-7 && (v - t).abs() < 1e-7, "({s}, {t}) mapped back to ({u}, {v})");
    }
}

#[test]
fn outside_click_projects_onto_the_sloping_mesh_edge() {
    let base = BezierMesh::identity([0.0, 0.0, 120.0, 120.0], 1, 1);
    let horizontal = base.map_points(|[x, y]| [x + y, y]);
    let vertical = base.map_points(|[x, y]| [x, x + y]);
    // Move along the normal to each edge. The nearest point stays at the same
    // fraction of the edge, between coarse grid samples.
    let f = 0.47;
    let cases = [
        (&horizontal, 0.0, f, [-36.0, 36.0]),
        (&horizontal, 1.0, f, [36.0, -36.0]),
        (&vertical, f, 0.0, [36.0, -36.0]),
        (&vertical, f, 1.0, [-36.0, 36.0]),
        // The unconstrained step crosses both bounds, but the nearest point is not the corner.
        (&horizontal, 0.0, 0.87, [-36.0, 36.0]),
    ];
    for (mesh, s, t, normal) in cases {
        let [x, y] = mesh.eval(s, t);
        let (u, v) = mesh.param_at([x + normal[0], y + normal[1]]);
        assert!((u - s).abs() < 1e-7 && (v - t).abs() < 1e-7, "expected ({s}, {t}), got ({u}, {v})");
    }
}

#[test]
fn outside_click_stays_at_the_nearest_point_on_a_bowed_edge() {
    let mut mesh = BezierMesh::identity([0.0, 0.0, 120.0, 120.0], 1, 1);
    // The left edge has x = 240 * (t - 0.5)^2, y = 120 * t.
    // Its midpoint is both the leftmost point and level with the click.
    for (row, offset) in mesh.points.as_chunks_mut::<4>().0.iter_mut().zip([60.0, -20.0, -20.0, 60.0]) {
        for point in row {
            point[0] += offset;
        }
    }
    let (s, t) = mesh.param_at([-120.0, 60.0]);
    assert!(s.abs() < 1e-7 && (t - 0.5).abs() < 1e-7, "expected the edge midpoint, got ({s}, {t})");
}

#[test]
fn interior_split_survives_a_newton_step_past_a_curved_edge() {
    // The first mesh needs a shorter step. On the second mesh the nearest
    // edge sample is in a different bend from the point we clicked.
    for (offsets, u, v) in [([7200.0, -2400.0, -2400.0, 7200.0], 0.982, 0.49), ([0.0, -3600.0, -5040.0, 8640.0], 0.17, 0.68)] {
        let mut mesh = BezierMesh::identity([0.0, 0.0, 120.0, 120.0], 1, 1);
        for (row, offset) in mesh.points.as_chunks_mut::<4>().0.iter_mut().zip(offsets) {
            for point in row {
                point[0] += offset;
            }
        }
        let (s, t) = mesh.param_at(mesh.eval(u, v));
        assert!((s - u).abs() < 1e-7 && (t - v).abs() < 1e-7, "expected ({u}, {v}), got ({s}, {t})");
        assert!(mesh.split_u(s));
    }
}

#[test]
fn clicked_split_near_edge_does_not_snap_to_boundary() {
    let mut mesh = BezierMesh::identity(B, 2, 2);
    let (u, v) = mesh.param_at(mesh.eval(0.99, 0.99));
    assert!(mesh.split_u(u));
    assert!(mesh.split_v(v));
    assert!(mesh.is_valid());
}

/// #22370: every preset's bend handle is a point a drag can bring back: the bend found for the handle's own place is
/// the bend it was drawn at, on a wide and a tall box, both orientations, either sign.
#[test]
fn every_presets_bend_handle_leads_back_to_its_bend() {
    for bounds in [[200.0, 150.0, 600.0, 450.0], [10.0, 20.0, 106.0, 276.0]] {
        for style in WarpStyle::PRESETS {
            for vertical in [false, true] {
                for bend in [-70.0, -20.0, 35.0, 80.0] {
                    let w = Warp { vertical, ..Warp::preset(style, bend, bounds) };
                    let at = w.bend_handle().expect("a preset has a bend handle");
                    let found = w.bend_for_handle(at);
                    let back = Warp { bend: found, ..w.clone() }.bend_handle().unwrap();
                    assert!((back[0] - at[0]).hypot(back[1] - at[1]) < 1e-6, "{style:?} vertical {vertical} at {bend}: {found}");
                }
            }
        }
    }
    assert_eq!(Warp::none([0.0, 0.0, 10.0, 10.0]).bend_handle(), None, "no warp, no handle");
}

/// #22370, measured on the reference application over a 400 x 300 box at (200, 150): Arch 50's handle sits on the
/// lifted top centre, Flag 50's a quarter of the way along the top, a vertical Flag's a quarter of the way down the
/// left side; dragged up, Arch's handle at (400, 35) read Bend 66.2 and Flag's at (300, 34) read 68.4.
#[test]
fn the_bend_handle_sits_and_follows_as_the_reference_measured() {
    let b = [200.0, 150.0, 600.0, 450.0];
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1.5;
    let arch = Warp::preset(WarpStyle::Arch, 50.0, b);
    let at = arch.bend_handle().unwrap();
    assert!(near(at, [400.0, 66.5]), "Arch 50: {at:?}");
    assert!((arch.bend_for_handle([400.0, 35.0]) - 66.2).abs() < 0.5, "{}", arch.bend_for_handle([400.0, 35.0]));
    let flag = Warp::preset(WarpStyle::Flag, 50.0, b);
    let at = flag.bend_handle().unwrap();
    assert!(near(at, [300.0, 65.0]), "Flag 50: {at:?}");
    assert!((flag.bend_for_handle([300.0, 34.0]) - 68.4).abs() < 0.5, "{}", flag.bend_for_handle([300.0, 34.0]));
    let upright = Warp { vertical: true, ..Warp::preset(WarpStyle::Flag, 68.4, b) }.bend_handle().unwrap();
    assert!(near(upright, [45.5, 224.5]), "vertical Flag 68.4: {upright:?}");
    for (style, want) in [
        (WarpStyle::ArcLower, [400.0, 532.5]),
        (WarpStyle::Wave, [300.0, 341.5]),
        (WarpStyle::Rise, [200.0, 449.5]),
        (WarpStyle::Fisheye, [400.0, 233.0]),
        (WarpStyle::Twist, [350.0, 287.0]),
        (WarpStyle::Inflate, [400.0, 112.0]),
    ] {
        let at = Warp::preset(style, 50.0, b).bend_handle().unwrap();
        assert!(near(at, want), "{style:?} 50: {at:?} against {want:?}");
    }
}

/// #22370: where the handle sits still for every bend (Arch with V 100 folds its top edge to one point), a drag keeps
/// the current bend instead of jumping to an end of the range.
#[test]
fn a_handle_that_does_not_move_keeps_the_bend() {
    let w = Warp { v_distort: 100.0, ..Warp::preset(WarpStyle::Arch, 50.0, [200.0, 150.0, 600.0, 450.0]) };
    let at = w.bend_handle().unwrap();
    assert_eq!(Warp { bend: -80.0, ..w.clone() }.bend_handle(), Some(at), "the handle sits still for every bend");
    for target in [at, [at[0], at[1] - 40.0], [at[0] + 25.0, at[1] + 10.0]] {
        assert_eq!(w.bend_for_handle(target), 50.0, "a drag to {target:?} keeps Bend 50");
    }
}

/// A 2 × 2 grid over (100, 100)-(300, 300), its inner split point (24) at (200, 200) with handles 100/3 px long.
fn two_by_two() -> Warp {
    let bounds = [100.0, 100.0, 300.0, 300.0];
    Warp::custom(BezierMesh::identity(bounds, 2, 2), bounds)
}

/// Point `k` as seen from the inner split point of [`two_by_two`].
fn from_centre(mesh: &BezierMesh, k: usize) -> [f64; 2] {
    [mesh.points[k][0] - mesh.points[24][0], mesh.points[k][1] - mesh.points[24][1]]
}

fn near(a: [f64; 2], b: [f64; 2], tolerance: f64) -> bool {
    (a[0] - b[0]).abs() <= tolerance && (a[1] - b[1]).abs() <= tolerance
}

#[test]
fn a_smooth_points_opposite_handle_turns_with_the_dragged_one_and_keeps_its_length() {
    let w = two_by_two();
    let mesh = w.mesh.clone().unwrap();
    for (dragged, other, d) in [(25, 23, [0.0, -40.0]), (23, 25, [5.0, 30.0]), (31, 17, [40.0, 0.0]), (17, 31, [-20.0, 9.0])] {
        let out = w.drag_handle(&mesh, dragged, d).unwrap();
        let (a, b, length) = (from_centre(&out, dragged), from_centre(&out, other), from_centre(&mesh, other));
        assert!(near(a, [from_centre(&mesh, dragged)[0] + d[0], from_centre(&mesh, dragged)[1] + d[1]], 1e-9), "{dragged} lands on the pointer");
        assert!((a[0] * b[1] - a[1] * b[0]).abs() < 1e-6 && a[0] * b[0] + a[1] * b[1] < 0.0, "{other} is opposite {dragged}: {a:?} {b:?}");
        assert!((b[0].hypot(b[1]) - length[0].hypot(length[1])).abs() < 1e-9, "{other} keeps its length");
    }
}

#[test]
fn a_smooth_inner_points_whole_cross_turns_with_the_dragged_handle() {
    let w = two_by_two();
    let mesh = w.mesh.clone().unwrap();
    let turned = |a: [f64; 2], b: [f64; 2]| (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
    for (dragged, d) in [(25, [30.0, -50.0]), (23, [5.0, 30.0]), (31, [40.0, 0.0]), (17, [-20.0, 9.0])] {
        let out = w.drag_handle(&mesh, dragged, d).unwrap();
        let angle = turned(from_centre(&mesh, dragged), from_centre(&out, dragged));
        for other in [17, 23, 25, 31].into_iter().filter(|&k| k != dragged) {
            let (a, b) = (from_centre(&mesh, other), from_centre(&out, other));
            assert!((turned(a, b) - angle).abs() < 1e-9, "{other} turns as far as {dragged}: {a:?} {b:?}");
            assert!((a[0].hypot(a[1]) - b[0].hypot(b[1])).abs() < 1e-9, "{other} keeps its length");
        }
        // The point between two handles goes where they carry it, so no line close to the split point creases.
        for (between, h, v) in [(16, 23, 17), (18, 25, 17), (30, 23, 31), (32, 25, 31)] {
            let (h, v) = (from_centre(&out, h), from_centre(&out, v));
            assert!(near(from_centre(&out, between), [h[0] + v[0], h[1] + v[1]], 1e-9), "{between}");
        }
    }
}

#[test]
fn an_edge_points_inward_handle_stays_when_the_edge_turns() {
    let w = two_by_two();
    let mesh = w.mesh.clone().unwrap();
    // The top edge's split point is 3, the left edge's 21; 10 and 22 are their inward handles.
    for (dragged, other, inward) in [(4, 2, 10), (28, 14, 22)] {
        let out = w.drag_handle(&mesh, dragged, [12.0, -30.0]).unwrap();
        assert_ne!(out.points[other], mesh.points[other], "{other} turns");
        assert_eq!(out.points[inward], mesh.points[inward], "{inward} stays");
    }
}

#[test]
fn a_smooth_handle_dragged_off_its_point_puts_the_opposite_one_straight_across() {
    let w = two_by_two();
    let mesh = w.mesh.clone().unwrap();
    let start = from_centre(&mesh, 25);
    let on_point = w.drag_handle(&mesh, 25, [-start[0], -start[1]]).unwrap();
    assert_eq!(on_point.points[25], on_point.points[24]);
    assert_eq!(on_point.points[23], mesh.points[23], "nothing to turn to");
    let out = w.drag_handle(&on_point, 25, [0.0, -40.0]).unwrap();
    let length = from_centre(&mesh, 23);
    assert!(near(from_centre(&out, 25), [0.0, -40.0], 1e-9));
    assert!(near(from_centre(&out, 23), [0.0, length[0].hypot(length[1])], 1e-9), "{:?}", from_centre(&out, 23));
}

#[test]
fn very_long_handles_turn_without_collapsing() {
    let mesh = BezierMesh::identity([-1e155, -1e155, 1e155, 1e155], 2, 2);
    let out = mesh.with_dragged_handle(25, [0.0, -4e154], false).unwrap();
    let (a, b, before) = (from_centre(&out, 25), from_centre(&out, 23), from_centre(&mesh, 23));
    assert!((b[0].hypot(b[1]) / before[0].hypot(before[1]) - 1.0).abs() < 1e-9, "the opposite handle keeps its length: {b:?}");
    assert!((a[0] / b[0] - a[1] / b[1]).abs() < 1e-9 && a[0] / b[0] < 0.0, "and lies opposite: {a:?} {b:?}");
}

#[test]
fn a_corners_handles_move_alone_and_converting_back_puts_them_on_one_line() {
    let w = two_by_two().with_converted_anchor(24).unwrap();
    assert!(w.is_corner(24) && w.mesh == two_by_two().mesh, "smooth to corner moves nothing");
    let before = w.mesh.clone().unwrap();
    let dragged = w.drag_handle(&before, 25, [0.0, -40.0]).unwrap();
    for (k, (a, b)) in dragged.points.iter().zip(&before.points).enumerate() {
        assert!(k % 7 > 3 || a == b, "point {k}, left of or on the split line, stays");
    }
    let back = Warp { mesh: Some(dragged), ..w }.with_converted_anchor(24).unwrap();
    assert!(!back.is_corner(24));
    let mesh = back.mesh.unwrap();
    // As measured: the line from handle to handle, (-33.3, 0) to (33.3, -40), and the handles' projections on it.
    assert!(near(from_centre(&mesh, 25), [42.2, -25.3], 0.1), "{:?}", from_centre(&mesh, 25));
    assert!(near(from_centre(&mesh, 23), [-24.5, 14.7], 0.1), "{:?}", from_centre(&mesh, 23));
    assert!(near(from_centre(&mesh, 17), from_centre(&before, 17), 1e-9), "the pair across lay on a line already");
}

#[test]
fn handles_on_one_spot_go_to_opposite_sides_when_the_corner_becomes_smooth() {
    let w = two_by_two().with_converted_anchor(24).unwrap();
    let mut mesh = w.mesh.clone().unwrap();
    let spot = [mesh.points[24][0] + 30.0, mesh.points[24][1] - 40.0];
    (mesh.points[23], mesh.points[25]) = (spot, spot);
    let mesh = Warp { mesh: Some(mesh), ..w }.with_converted_anchor(24).unwrap().mesh.unwrap();
    assert!(near(from_centre(&mesh, 25), [30.0, -40.0], 1e-9), "{:?}", from_centre(&mesh, 25));
    assert!(near(from_centre(&mesh, 23), [-30.0, 40.0], 1e-9), "{:?}", from_centre(&mesh, 23));
}

#[test]
fn only_points_on_a_split_line_convert() {
    let w = two_by_two();
    // The grid's corners, a handle, a point inside a patch and none at all.
    for index in [0, 6, 42, 48, 25, 8, 49, usize::MAX] {
        assert!(w.with_converted_anchor(index).is_none(), "{index}");
    }
    for index in [3, 21, 24, 27, 45] {
        assert!(w.with_converted_anchor(index).is_some_and(|c| c.is_corner(index)), "{index}");
    }
    assert!(Warp::preset(WarpStyle::Arc, 30.0, w.bounds).with_converted_anchor(3).is_none());
    // An edge point has no line across the border: its inward handle has no opposite one, so it moves with the two
    // points beside it and nothing else, at a smooth point and at a corner.
    let mesh = w.mesh.as_ref().unwrap();
    for warp in [w.clone(), w.with_converted_anchor(3).unwrap()] {
        let out = warp.drag_handle(mesh, 10, [3.0, 3.0]).unwrap();
        for (k, (a, b)) in mesh.points.iter().zip(&out.points).enumerate() {
            let moved = if [9, 10, 11].contains(&k) { [a[0] + 3.0, a[1] + 3.0] } else { *a };
            assert_eq!(*b, moved, "{k}");
        }
    }
    // The grid's own corners and the points inside a patch have none to move.
    for index in [1, 5, 7, 43, 8, 16, 49] {
        assert!(w.drag_handle(mesh, index, [3.0, 3.0]).is_none(), "{index}");
    }
}

#[test]
fn a_corner_stays_on_its_own_line_when_another_is_very_close() {
    let w = two_by_two();
    let flat = BezierMesh::fit(&|s, t| [100.0 + 200.0 * s, 100.0 + 200.0 * t], vec![0.0, 1e-10, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
    let corner = Warp::custom(flat, w.bounds).with_converted_anchor(3).unwrap();
    assert!(corner.is_corner(3) && !corner.is_corner(6));
    let corners = corner.corners.clone();
    assert_eq!(corner.clone().with_corners(&corners).corners, corners);
    // Inside the grid, where the edge beside the removed line has a split point of its own.
    let inner = Warp { corners: vec![[1e-10, 0.5]], ..corner };
    let mut mesh = inner.mesh.clone().unwrap();
    assert!(mesh.remove_split_u(1));
    assert!(Warp::custom(mesh, inner.bounds).with_corners(&inner.corners).corners.is_empty(), "the corner goes with its line");
}

#[test]
fn hostile_corners_and_drags_are_refused_or_dropped() {
    let w = two_by_two();
    let kept = w.clone().with_corners(&[[f64::NAN, 0.5], [0.5, 0.5], [0.5, 0.5], [0.0, 0.0], [0.7, 0.5], [f64::INFINITY, -1.0]]);
    assert_eq!(kept.corners, [[0.5, 0.5]], "only the split point, once");
    let mesh = w.mesh.clone().unwrap();
    assert!(w.drag_handle(&mesh, 25, [f64::NAN, 0.0]).is_none());
    assert!(w.drag_handle(&mesh, 25, [f64::MAX, f64::MAX]).is_none_or(|m| m.is_valid()));
    let broken = BezierMesh { points: mesh.points[..30].to_vec(), ..mesh };
    assert!(w.drag_handle(&broken, 25, [1.0, 1.0]).is_none());
    let corner = Warp { mesh: Some(broken), corners: vec![[0.5, 0.5]], ..w };
    assert!(corner.with_converted_anchor(24).is_none());
}

#[test]
fn a_malformed_mesh_is_refused_in_both_directions() {
    let w = two_by_two();
    let mut mesh = w.mesh.clone().unwrap();
    mesh.points[0] = [f64::NAN, 0.0];
    let smooth = Warp { mesh: Some(mesh), ..w };
    assert!(smooth.with_converted_anchor(24).is_none(), "smooth to corner");
    let corner = Warp { corners: vec![[0.5, 0.5]], ..smooth };
    assert!(corner.with_converted_anchor(24).is_none(), "corner to smooth");
}
