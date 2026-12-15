//! #12502: Grid › Custom… builds a columns × rows warp grid. `edit.transform.warpGrid` takes
//! `columns` and `rows` (whole numbers 1…50, the reference's Custom Grid Size range) next to the
//! square `size`, keeps the surface, and refuses anything else with an error, never a panic.

use super::*;

/// The 400 x 300 box of the warp being edited, at (200, 150).
const BOX: [f64; 4] = [200.0, 150.0, 600.0, 450.0];

/// An 800 x 600 document with a painted pixel layer, the active one.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [0.8, 0.2, 0.1, 1.0]);
        surface.fill_rect(Rect::new(200, 150, 400, 300), &px);
        Ok(())
    })
    .unwrap();
    s
}

/// A one-patch warp over [`BOX`] with its top-left corner pulled 30 px right and 20 px down.
fn bent() -> Warp {
    let mut mesh = BezierMesh::identity(BOX, 1, 1);
    mesh.points[0][0] += 30.0;
    mesh.points[0][1] += 20.0;
    Warp::custom(mesh, BOX)
}

/// Runs the grid command on the warp being edited, as the Free Transform warp session does.
fn regrid(s: &mut Session, warp: &Warp, extra: Value) -> Warp {
    let mut p = json!({"warp": warp});
    for (key, value) in extra.as_object().unwrap() {
        p[key] = value.clone();
    }
    let r = s.execute("edit.transform.warpGrid", p).unwrap();
    serde_json::from_value(r["warp"].clone()).unwrap()
}

/// The knots of `n` even patches, written out by hand for the cases below.
fn even(n: usize) -> Vec<f64> {
    match n {
        1 => vec![0.0, 1.0],
        2 => vec![0.0, 0.5, 1.0],
        4 => vec![0.0, 0.25, 0.5, 0.75, 1.0],
        _ => unreachable!("no hand-written knots for {n}"),
    }
}

#[test]
fn columns_four_rows_two_gives_four_by_two_even_patches_with_every_intersection_an_anchor() {
    let mut s = session();
    let flat = Warp::custom(BezierMesh::identity(BOX, 1, 1), BOX);
    let out = regrid(&mut s, &flat, json!({"columns": 4, "rows": 2}));
    assert_eq!(out.style, WarpStyle::Custom);
    let m = out.mesh.unwrap();
    assert_eq!(m.us, even(4), "four columns");
    assert_eq!(m.vs, even(2), "two rows");
    assert_eq!((m.nx(), m.ny()), (13, 7), "3 × 4 + 1 points across, 3 × 2 + 1 down");
    // Every intersection is an anchor, the interior ones too: on an untouched box at x = 200 + 100 i,
    // y = 150 + 150 j.
    for j in 0..=2 {
        for i in 0..=4 {
            let p = m.point(i * 3, j * 3);
            let want = [200.0 + 100.0 * i as f64, 150.0 + 150.0 * j as f64];
            assert!((p[0] - want[0]).abs() < 1e-6 && (p[1] - want[1]).abs() < 1e-6, "anchor ({i}, {j}) at {p:?}, want {want:?}");
        }
    }
    assert!(m.is_valid());
}

#[test]
fn a_custom_grid_keeps_the_bent_surface() {
    let mut s = session();
    let w = bent();
    let before = w.to_mesh(1, 1);
    let m = regrid(&mut s, &w, json!({"columns": 2, "rows": 4})).mesh.unwrap();
    assert_eq!((m.us.clone(), m.vs.clone()), (even(2), even(4)));
    for (u, v) in [(0.0, 0.0), (0.5, 0.5), (0.25, 0.75), (1.0, 1.0)] {
        let (got, want) = (m.eval(u, v), before.eval(u, v));
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "({u}, {v}): {got:?}, want {want:?}");
    }
    assert!((m.point(0, 0)[0] - 230.0).abs() < 1e-6, "the pulled corner stays pulled");
}

#[test]
fn a_custom_grid_on_a_smart_object_is_one_history_step() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let past = s.active().unwrap().history.past_len();
    let reply = s.execute("edit.transform.warpGrid", json!({"columns": 3, "rows": 5})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "one step");
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let LayerContent::Smart(sm) = &layer.content else { panic!("still a smart object") };
    let mesh = sm.warp.as_ref().and_then(|w| w.mesh.as_ref()).expect("a stored mesh");
    assert_eq!((mesh.us.len(), mesh.vs.len()), (4, 6), "3 columns, 5 rows");
    assert_eq!(json!(sm.warp), reply["warp"]);
}

#[test]
fn the_ends_of_the_range_are_taken() {
    let mut s = session();
    let flat = Warp::custom(BezierMesh::identity(BOX, 1, 1), BOX);
    let one = regrid(&mut s, &flat, json!({"columns": 1, "rows": 1})).mesh.unwrap();
    assert_eq!((one.us.clone(), one.vs.clone()), (even(1), even(1)));
    let most = regrid(&mut s, &flat, json!({"columns": 50, "rows": 50})).mesh.unwrap();
    assert_eq!((most.us.len(), most.vs.len()), (51, 51));
}

#[test]
fn bad_columns_and_rows_are_errors_not_panics() {
    let mut s = session();
    let w = serde_json::to_value(bent()).unwrap();
    let cases = [
        json!({"columns": 0, "rows": 3}),
        json!({"columns": 3, "rows": 0}),
        json!({"columns": 51, "rows": 3}),
        json!({"columns": 3, "rows": 99}),
        json!({"columns": -1, "rows": 3}),
        json!({"columns": 2.5, "rows": 3}),
        json!({"columns": "4", "rows": 2}),
        json!({"columns": null, "rows": 2}),
        json!({"columns": [4], "rows": 2}),
        json!({"columns": 4}),
        json!({"rows": 2}),
        json!({"columns": 4, "rows": 2, "size": 3}),
        json!({"columns": 1e300, "rows": 2}),
        json!({"columns": u64::MAX, "rows": 2}),
    ];
    for case in cases {
        let mut p = case.clone();
        p["warp"] = w.clone();
        let e = s.execute("edit.transform.warpGrid", p).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }), "{case}: {e}");
    }
    // And the same on the stored smart object, which has no inline warp.
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let past = s.active().unwrap().history.past_len();
    assert!(s.execute("edit.transform.warpGrid", json!({"columns": 0, "rows": 2})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), past, "a refused call adds no step");
}

#[test]
fn the_square_size_calls_keep_working() {
    let mut s = session();
    let w = bent();
    for (size, n) in [(json!(3), 3), (json!("4"), 4), (json!("default"), 1), (json!(64), 64)] {
        let m = regrid(&mut s, &w, json!({"size": size})).mesh.unwrap();
        assert_eq!((m.us.len(), m.vs.len()), (n + 1, n + 1), "size {size}");
    }
    assert!(s.execute("edit.transform.warpGrid", json!({"warp": w, "size": 65})).is_err(), "size keeps its own 1…64");
}
