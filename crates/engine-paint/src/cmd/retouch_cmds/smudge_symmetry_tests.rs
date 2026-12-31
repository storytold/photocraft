//! #35006: Painting symmetry for the Smudge tool (committed strokes, live preview parity,
//! multi-axis/path symmetry, selection, mask, Sample All Layers, Finger Painting, and undo).
use super::*;
use crate::retouch_cmds::LiveRetouchExt;

fn symmetric_bars_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("fixture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 200, 100), &[1.0, 1.0, 1.0, 1.0]);
        // Mirrored red bars across x = 100: [20, 40) and [160, 180).
        surface.fill_rect(Rect::new(20, 20, 40, 80), &[1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(160, 20, 180, 80), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    s
}

fn layer_pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

fn pixel_at(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let buf = surf.read_region(Rect::new(x, y, x + 1, y + 1));
    [buf[0], buf[1], buf[2], buf[3]]
}

#[test]
fn vertical_symmetry_smudges_both_sides_in_one_undo_step() {
    let mut s = symmetric_bars_session();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    let before = layer_pixels(&s);
    let history = s.active().unwrap().history.past_len();

    s.execute("paint.smudge", json!({"points": [[30, 50], [65, 50]], "size": 16, "hardness": 100, "spacing": 25, "strength": 85})).unwrap();

    // Primary drags red rightward into white (around x = 55); mirror drags red leftward into white (around x = 144).
    let left = pixel_at(&s, 55, 50);
    let right = pixel_at(&s, 144, 50);
    assert!(left[1] < 0.7 && left[0] > 0.9, "primary side should smudge red into white: {left:?}");
    assert!(right[1] < 0.7 && right[0] > 0.9, "mirrored side should smudge red into white: {right:?}");
    assert!((left[1] - right[1]).abs() < 0.05, "mirrored smudge should match primary side: left={left:?} right={right:?}");

    assert_eq!(s.active().unwrap().history.past_len(), history + 1, "one undo step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(layer_pixels(&s), before, "undo restores both primary and mirrored sides");
}

#[test]
fn radial_mandala_and_path_symmetry_smudge_all_arms() {
    // 1. Radial (4-way rotation around 100, 100) with finger painting on white canvas.
    let mut radial = crate::session();
    radial.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    radial.execute("layer.new.layer", json!({"name": "Radial"})).unwrap();
    radial
        .edit("white", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 200), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    radial.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    radial.execute("paint.setSymmetry", json!({"mode": "radial", "center": [100, 100], "axes": 4})).unwrap();
    radial.execute("paint.smudge", json!({"points": [[130, 100], [160, 100]], "size": 14, "hardness": 100, "strength": 80, "fingerPainting": true})).unwrap();
    for (x, y) in [(140, 100), (100, 140), (60, 100), (100, 60)] {
        let px = pixel_at(&radial, x, y);
        assert!(px[1] < 0.8 && px[0] > 0.9, "radial arm at ({x}, {y}) should receive smudged red: {px:?}");
    }

    // 2. Mandala (3 axes => 6 symmetric arms) with finger painting.
    let mut mandala = crate::session();
    mandala.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    mandala.execute("layer.new.layer", json!({"name": "Mandala"})).unwrap();
    mandala
        .edit("white", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 200), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    mandala.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    mandala.execute("paint.setSymmetry", json!({"mode": "mandala", "center": [100, 100], "axes": 3})).unwrap();
    let sym = mandala.active().unwrap().symmetry.clone().unwrap();
    let stroke_pts = [StrokePoint::new(135.0, 110.0, 1.0), StrokePoint::new(155.0, 115.0, 1.0)];
    let reflected = sym.reflected_passes(&stroke_pts);
    assert_eq!(reflected.len(), 5, "3-axis mandala has 5 mirrored passes");
    mandala.execute("paint.smudge", json!({"points": [[135, 110], [155, 115]], "size": 12, "hardness": 100, "strength": 85, "fingerPainting": true})).unwrap();
    for pass in std::iter::once(stroke_pts.to_vec()).chain(reflected) {
        let mid = pass[0];
        let px = pixel_at(&mandala, mid.x.round() as i32, mid.y.round() as i32);
        assert!(px[0] < 0.8 && px[2] > 0.9, "mandala arm at ({:.1}, {:.1}) should receive blue: {px:?}", mid.x, mid.y);
    }

    // 3. Path symmetry (work path vertical line at x = 100).
    let mut path_s = symmetric_bars_session();
    path_s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"knots": [[100, 0], [100, 100]]}]}})).unwrap();
    path_s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
    path_s.execute("paint.smudge", json!({"points": [[30, 50], [65, 50]], "size": 16, "hardness": 100, "strength": 85})).unwrap();
    let right = pixel_at(&path_s, 144, 50);
    assert!(right[1] < 0.7 && right[0] > 0.9, "path symmetry should mirror smudge across work path: {right:?}");
}

#[test]
fn live_preview_matches_committed_replay_including_axis_start_and_crossing() {
    let cases: &[(&str, Vec<[f64; 2]>, bool, bool)] = &[
        ("off-axis no-smoothing", (0..=10).map(|i| [30.0 + i as f64 * 3.5, 50.0]).collect(), false, false),
        ("off-axis smoothing", (0..=10).map(|i| [30.0 + i as f64 * 3.5, 50.0]).collect(), true, false),
        ("finger painting", (0..=8).map(|i| [30.0 + i as f64 * 4.0, 50.0]).collect(), false, true),
        ("starts on axis", (0..=8).map(|i| [100.0 + i as f64 * 4.0, 50.0]).collect(), false, true),
        ("crosses axis", (0..=12).map(|i| [82.0 + i as f64 * 3.0, 50.0]).collect(), false, true),
    ];

    for (name, pts, smoothing, finger) in cases {
        let mut live_s = symmetric_bars_session();
        let mut replay_s = symmetric_bars_session();
        for s in [&mut live_s, &mut replay_s] {
            s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": smoothing}}})).unwrap();
            s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
        }
        let params = json!({
            "points": pts,
            "size": 16,
            "hardness": 100,
            "spacing": 25,
            "strength": 60,
            "fingerPainting": finger,
        });
        let mut start = params.clone();
        start["points"] = json!([pts[0]]);
        let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
        for p in &pts[1..] {
            live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
        }
        live_s.offer_live_dab(live).unwrap();
        let res = live_s.execute("paint.smudge", params.clone()).unwrap();
        assert_eq!(res["fromLive"], true, "{name}: commit should take live pixels");
        replay_s.execute("paint.smudge", params).unwrap();
        assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "{name}: live preview commit must match replay bit-for-bit");
    }

    // A stroke lying strictly along the vertical axis must not double-smudge.
    let mut sym_s = symmetric_bars_session();
    let mut plain_s = symmetric_bars_session();
    sym_s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    let axis_params = json!({"points": [[100, 20], [100, 80]], "size": 14, "hardness": 100, "strength": 50, "fingerPainting": true});
    sym_s.execute("paint.smudge", axis_params.clone()).unwrap();
    plain_s.execute("paint.smudge", axis_params).unwrap();
    assert_eq!(layer_pixels(&sym_s), layer_pixels(&plain_s), "axis-coincident stroke must not double-smudge");

    // Changing symmetry mid-stroke invalidates the live commit offer.
    let mut s = symmetric_bars_session();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    let live = LiveDab::begin(&s, "paint.smudge", &json!({"points": [[30, 50]], "size": 12, "strength": 60})).unwrap();
    s.execute("paint.symmetryDisable", json!({})).unwrap();
    assert!(s.offer_live_dab(live).is_err(), "changing symmetry mid-stroke must reject stale live commit");
}

#[test]
fn selection_mask_and_sample_all_layers_respect_smudge_symmetry() {
    // 1. Selection covering only the left half blocks the mirrored right arm.
    let mut sel_s = symmetric_bars_session();
    sel_s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    sel_s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let before_right = pixel_at(&sel_s, 144, 50);
    sel_s.execute("paint.smudge", json!({"points": [[30, 50], [65, 50]], "size": 16, "hardness": 100, "strength": 85})).unwrap();
    assert!(pixel_at(&sel_s, 55, 50)[1] < 0.7, "selected primary side smudges");
    assert_eq!(pixel_at(&sel_s, 144, 50), before_right, "unselected mirrored side stays untouched");

    // 2. Layer mask target smudges symmetrically.
    let mut mask_s = symmetric_bars_session();
    mask_s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    mask_s
        .edit("mask fixture", |doc, active| {
            let mask = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            mask.surface.fill_rect(Rect::new(20, 20, 40, 80), &[0.0]);
            mask.surface.fill_rect(Rect::new(160, 20, 180, 80), &[0.0]);
            Ok(())
        })
        .unwrap();
    mask_s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    mask_s.execute("paint.smudge", json!({"points": [[30, 50], [65, 50]], "size": 16, "hardness": 100, "strength": 85, "target": "mask"})).unwrap();
    let st = mask_s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    let m_left = mask.surface.read_region(Rect::new(55, 50, 56, 51))[0];
    let m_right = mask.surface.read_region(Rect::new(144, 50, 145, 51))[0];
    assert!(m_left < 0.7 && m_right < 0.7, "mask smudges symmetrically: left={m_left} right={m_right}");

    // 3. Sample All Layers on an empty top layer pulls colour from below on both sides.
    let mut all_s = symmetric_bars_session();
    all_s.execute("layer.new.layer", json!({"name": "Empty Top"})).unwrap();
    all_s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    all_s.execute("paint.smudge", json!({"points": [[30, 50], [65, 50]], "size": 16, "hardness": 100, "strength": 85, "sampleAllLayers": true})).unwrap();
    let top_left = pixel_at(&all_s, 55, 50);
    let top_right = pixel_at(&all_s, 144, 50);
    assert!(top_left[3] > 0.5 && top_left[0] > 0.9 && top_left[1] < 0.7, "primary side pulls red from below: {top_left:?}");
    assert!(top_right[3] > 0.5 && top_right[0] > 0.9 && top_right[1] < 0.7, "mirrored side pulls red from below: {top_right:?}");
}

#[test]
fn live_preview_matches_replay_after_multi_point_axis_prefix() {
    let mut live_s = symmetric_bars_session();
    let mut replay_s = symmetric_bars_session();
    for s in [&mut live_s, &mut replay_s] {
        // Paint a horizontal colour split across the vertical symmetry axis so dab order along
        // the axis visibly affects the smudged pixels.
        s.edit("axis edge", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(80, 0, 120, 38), &[0.2, 0.8, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}}})).unwrap();
        s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [100, 50]})).unwrap();
    }
    // Multiple points along x = 100 (several dabs while mirror.distinct == false), then branching off-axis.
    let pts = vec![[100.0, 20.0], [100.0, 35.0], [100.0, 50.0], [115.0, 50.0], [130.0, 50.0]];
    let params = json!({"points": pts, "size": 16, "hardness": 100, "spacing": 25, "strength": 70, "fingerPainting": true});
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }
    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true);
    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "multi-point axis prefix must match replay bit-for-bit");
}

#[test]
fn live_preview_matches_replay_on_curved_symmetry_path() {
    let mut live_s = symmetric_bars_session();
    let mut replay_s = symmetric_bars_session();
    // Curved cubic Bézier work path so reflected segments have uneven arc lengths and dab counts
    // across incremental pushes, and overlap near the curve.
    let curved_path = json!({
        "name": "work",
        "path": {
            "subpaths": [{
                "knots": [
                    {"anchor": [100, 10], "out": [135, 35]},
                    {"anchor": [95, 90], "in": [60, 65]}
                ]
            }]
        }
    });
    for s in [&mut live_s, &mut replay_s] {
        s.edit("gradient", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(70, 15, 130, 50), &[0.9, 0.2, 0.1, 1.0]);
            surf.fill_rect(Rect::new(70, 50, 130, 85), &[0.1, 0.3, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}}})).unwrap();
        s.execute("path.set", curved_path.clone()).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
    }
    let pts: Vec<[f64; 2]> = (0..=14).map(|i| [84.0 + i as f64 * 2.5, 22.0 + i as f64 * 4.2]).collect();
    let params = json!({"points": pts, "size": 16, "hardness": 100, "spacing": 25, "strength": 75, "fingerPainting": true});
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }
    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true);
    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "curved path incremental live preview must match replay bit-for-bit");
}

fn white_square_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("white", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 200), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    s
}

#[test]
fn dual_symmetry_axis_click_deduplicates_coincident_reflected_passes() {
    let mut live_s = white_square_session();
    let mut replay_s = white_square_session();
    for s in [&mut live_s, &mut replay_s] {
        s.execute("paint.setSymmetry", json!({"mode": "dual", "center": [100, 100]})).unwrap();
    }
    let params = json!({
        "points": [[100, 30]],
        "size": 16,
        "hardness": 100,
        "flow": 50,
        "strength": 50,
        "fingerPainting": true,
    });
    let live = LiveDab::begin(&live_s, "paint.smudge", &params).unwrap();
    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true, "dual axis click should commit from live preview");

    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "dual axis click live preview must match replay bit-for-bit");

    let primary = pixel_at(&replay_s, 100, 30);
    let mirrored = pixel_at(&replay_s, 100, 170);
    assert!(primary[0] < 0.9 && primary[2] > 0.9, "primary click should paint blue: {primary:?}");
    assert_eq!(primary, mirrored, "coincident dual reflected passes must not paint [100, 170] stronger than [100, 30]");
}

#[test]
fn mandala_axis_click_deduplicates_coincident_reflected_passes() {
    let mut live_s = white_square_session();
    let mut replay_s = white_square_session();
    for s in [&mut live_s, &mut replay_s] {
        s.execute("paint.setSymmetry", json!({"mode": "mandala", "center": [100, 100], "axes": 3})).unwrap();
    }
    let params = json!({
        "points": [[100, 30]],
        "size": 16,
        "hardness": 100,
        "flow": 50,
        "strength": 50,
        "fingerPainting": true,
    });
    let live = LiveDab::begin(&live_s, "paint.smudge", &params).unwrap();
    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true, "mandala axis click should commit from live preview");

    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "mandala axis click live preview must match replay bit-for-bit");

    let sym = replay_s.active().unwrap().symmetry.clone().unwrap();
    let click = [StrokePoint::new(100.0, 30.0, 1.0)];
    let distinct = distinct_reflected_passes(&click, sym.reflected_passes(&click));
    assert_eq!(distinct.len(), 2, "3-axis mandala click on an axis has 2 distinct mirrored locations");

    let primary = pixel_at(&replay_s, 100, 30);
    assert!(primary[0] < 0.9 && primary[2] > 0.9, "primary click should paint blue: {primary:?}");
    for pass in &distinct {
        let p = pass[0];
        let mirrored = pixel_at(&replay_s, p.x.round() as i32, p.y.round() as i32);
        assert!(
            (primary[0] - mirrored[0]).abs() < 0.02 && (primary[1] - mirrored[1]).abs() < 0.02,
            "mandala mirrored location ({:.1}, {:.1}) should match primary strength without double-painting: primary={primary:?} mirrored={mirrored:?}",
            p.x,
            p.y,
        );
    }
}

#[test]
fn initially_coincident_arms_diverge_in_live_and_replay() {
    let cases: &[(&str, Value, Vec<[f64; 2]>)] = &[
        ("dual axis start then drag off-axis", json!({"mode": "dual", "center": [100, 100]}), vec![[100.0, 30.0], [115.0, 30.0], [130.0, 30.0]]),
        ("dual vertical axis then horizontal axis", json!({"mode": "dual", "center": [100, 100]}), vec![[100.0, 30.0], [30.0, 100.0]]),
        (
            "mandala axis start then drag off-axis",
            json!({"mode": "mandala", "center": [100, 100], "axes": 3}),
            vec![[100.0, 30.0], [115.0, 30.0], [130.0, 35.0]],
        ),
    ];

    for (name, sym_params, pts) in cases {
        let mut live_s = white_square_session();
        let mut replay_s = white_square_session();
        for s in [&mut live_s, &mut replay_s] {
            s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}}})).unwrap();
            s.execute("paint.setSymmetry", sym_params.clone()).unwrap();
        }
        let params = json!({
            "points": pts,
            "size": 14,
            "hardness": 100,
            "spacing": 25,
            "flow": 50,
            "strength": 80,
            "fingerPainting": true,
        });
        let mut start = params.clone();
        start["points"] = json!([pts[0]]);
        let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
        for p in &pts[1..] {
            live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
        }
        live_s.offer_live_dab(live).unwrap();
        let res = live_s.execute("paint.smudge", params.clone()).unwrap();
        assert_eq!(res["fromLive"], true, "{name}: commit should take live pixels");

        replay_s.execute("paint.smudge", params).unwrap();
        assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "{name}: live preview must match replay bit-for-bit");

        // Every distinct diverging arm's endpoint must be painted (non-white blue tint).
        let sym = replay_s.active().unwrap().symmetry.clone().unwrap();
        let stroke_pts: Vec<StrokePoint> = pts.iter().map(|p| StrokePoint::new(p[0], p[1], 1.0)).collect();
        let reflected = distinct_reflected_passes(&stroke_pts, sym.reflected_passes(&stroke_pts));
        assert_eq!(reflected.len(), sym.mirror_count(), "{name}: all arms should diverge and be retained");
        for pass in std::iter::once(stroke_pts).chain(reflected) {
            let end = pass.last().unwrap();
            let px = pixel_at(&replay_s, end.x.round() as i32, end.y.round() as i32);
            assert!(px[0] < 0.98 && px[2] > 0.95, "{name}: diverging arm endpoint ({:.1}, {:.1}) should be painted: {px:?}", end.x, end.y);
        }
    }
}

#[test]
fn curved_path_repeated_live_updates_stay_linear_and_match_replay() {
    let mut live_s = symmetric_bars_session();
    let mut replay_s = symmetric_bars_session();
    let curved_path = json!({
        "name": "work",
        "path": {
            "subpaths": [{
                "knots": [
                    {"anchor": [100, 10], "out": [135, 35]},
                    {"anchor": [95, 90], "in": [60, 65]}
                ]
            }]
        }
    });
    for s in [&mut live_s, &mut replay_s] {
        s.edit("gradient", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(70, 15, 130, 50), &[0.9, 0.2, 0.1, 1.0]);
            surf.fill_rect(Rect::new(70, 50, 130, 85), &[0.1, 0.3, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}}})).unwrap();
        s.execute("path.set", curved_path.clone()).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
    }

    // Repeat the curved-path segment forward and backward to reach 128 incremental points.
    let forward: Vec<[f64; 2]> = (0..=14).map(|i| [84.0 + i as f64 * 2.5, 22.0 + i as f64 * 4.2]).collect();
    let backward: Vec<[f64; 2]> = forward.iter().copied().rev().skip(1).collect();
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(128);
    let mut going_forward = true;
    while pts.len() < 128 {
        let seg = if going_forward { &forward } else { &backward };
        let start_idx = usize::from(!pts.is_empty() && going_forward);
        for &p in seg.iter().skip(start_idx) {
            if pts.len() == 128 {
                break;
            }
            pts.push(p);
        }
        going_forward = !going_forward;
    }

    let params = json!({"points": pts, "size": 16, "hardness": 100, "spacing": 25, "strength": 75, "fingerPainting": true});
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }
    assert_eq!(live.symmetric_replay_count(), 0, "curved-path incremental pushes must not trigger full-stroke replays");
    // Linear work bound: ~128 points at spacing 25% of 16px produces well under 2,000 total dabs
    // across both arms (versus >36,000 under quadratic full-stroke replay).
    assert!(live.applied_dab_count() < 2000, "curved-path live dab applications should scale linearly, got {}", live.applied_dab_count());

    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true, "curved-path 128-point stroke should commit from live preview");
    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "128-point curved-path live preview must match replay bit-for-bit");
}

#[test]
fn live_preview_shows_faster_arm_when_mirror_collapses_and_matches_replay() {
    let make_session = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
        s.edit("white", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 400), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}, "airbrush": false}})).unwrap();
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 150], [250, 150], [250, 250], [150, 250]]}]}}))
            .unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
        s
    };

    let mut live_s = make_session();
    let mut replay_s = make_session();
    // Every input point reflects to [200, 200] across the closed square path, so the mirror only
    // generates its initial dab while the primary arm keeps moving.
    let pts = [[200.0, 100.0], [300.0, 200.0], [200.0, 300.0], [100.0, 200.0]];
    let params = json!({
        "points": pts,
        "size": 16,
        "hardness": 100,
        "spacing": 25,
        "strength": 95,
        "fingerPainting": true,
    });
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    let layer_id = live_s.active().unwrap().active_layer.unwrap();
    let live_pixel = |live: &LiveDab, x: i32, y: i32| {
        let buf = live.doc.layer(layer_id).unwrap().surface().unwrap().read_region(Rect::new(x, y, x + 1, y + 1));
        [buf[0], buf[1], buf[2], buf[3]]
    };

    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }

    // Before offer_live_dab, the faster primary arm must already be visible on `live.doc` well
    // past its first dab at [200, 100], while the collapsed mirror dab at [200, 200] is also shown.
    let along_first_seg = live_pixel(&live, 220, 120);
    let at_second_corner = live_pixel(&live, 300, 200);
    let at_mirror = live_pixel(&live, 200, 200);
    assert!(along_first_seg[0] < 0.9 && along_first_seg[2] > 0.95, "primary arm must stay visible during live preview past dab 0: {along_first_seg:?}");
    assert!(at_second_corner[0] < 0.98 && at_second_corner[2] > 0.95, "primary arm corner [300, 200] must be visible before commit: {at_second_corner:?}");
    assert!(at_mirror[0] < 0.9 && at_mirror[2] > 0.95, "collapsed mirror dab at [200, 200] must be visible before commit: {at_mirror:?}");
    assert_eq!(live.symmetric_replay_count(), 0, "collapsing mirror must not trigger full-stroke replays");

    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params.clone()).unwrap();
    assert_eq!(res["fromLive"], true, "closed-square symmetry stroke should commit from live preview");
    replay_s.execute("paint.smudge", params).unwrap();
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s), "committed pixels must match replay bit-for-bit");
}

#[test]
fn collapsed_mirror_preview_visits_only_unapplied_steps() {
    let make_session = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
        s.edit("white", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 400), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}, "airbrush": false}})).unwrap();
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[150, 150], [250, 150], [250, 250], [150, 250]]}]}}))
            .unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
        s
    };

    let mut live_s = make_session();
    let mut replay_s = make_session();
    // 130 incremental 4 px steps along the top/right/bottom edges outside the closed square:
    // every point reflects to [200, 200] so the mirror stays at step 1 while primary advances
    // ~1 dab per push.
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(130);
    for i in 0..130 {
        let t = i as f64 * 4.0;
        let p = if t <= 100.0 {
            [200.0 + t, 100.0 + t]
        } else if t <= 200.0 {
            let u = t - 100.0;
            [300.0 - u, 200.0 + u]
        } else if t <= 300.0 {
            let u = t - 200.0;
            [200.0 - u, 300.0 - u]
        } else {
            let u = t - 300.0;
            [100.0 + u, 200.0 - u]
        };
        pts.push(p);
    }
    let params = json!({
        "points": pts,
        "size": 16,
        "hardness": 100,
        "spacing": 25,
        "strength": 90,
        "fingerPainting": true,
    });
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    let layer_id = live_s.active().unwrap().active_layer.unwrap();
    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }

    assert_eq!(live.symmetric_replay_count(), 0, "collapsed mirror must not trigger full-stroke replays");
    // Merging unapplied queue ranges visits each newly arrived step once (~180 steps), rather than
    // scanning from the stationary mirror's pm.done = 1 on every push (>15,000 iterations).
    assert!(
        live.preview_step_visit_count() <= live.applied_dab_count(),
        "preview loop must not scan gaps: visits={} applied={}",
        live.preview_step_visit_count(),
        live.applied_dab_count()
    );
    assert!(live.preview_step_visit_count() < 512, "preview step visits should stay linear, got {}", live.preview_step_visit_count());

    replay_s.execute("paint.smudge", params.clone()).unwrap();
    let live_before_commit = live.doc.layer(layer_id).unwrap().surface().unwrap().read_region(live.doc.bounds());
    assert_eq!(live_before_commit, layer_pixels(&replay_s), "live.doc before offer_live_dab must match replay bit-for-bit");

    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params).unwrap();
    assert_eq!(res["fromLive"], true);
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s));
}

#[test]
fn live_preview_before_commit_matches_replay_for_overlapping_unequal_arms() {
    let mut live_s = symmetric_bars_session();
    let mut replay_s = symmetric_bars_session();
    // Curved cubic Bézier work path where reflected segments have unequal arc lengths and
    // footprints overlap across the curve.
    let curved_path = json!({
        "name": "work",
        "path": {
            "subpaths": [{
                "knots": [
                    {"anchor": [100, 10], "out": [135, 35]},
                    {"anchor": [95, 90], "in": [60, 65]}
                ]
            }]
        }
    });
    for s in [&mut live_s, &mut replay_s] {
        s.edit("striped", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(70, 15, 130, 45), &[0.9, 0.2, 0.1, 1.0]);
            surf.fill_rect(Rect::new(70, 45, 130, 65), &[0.1, 0.8, 0.2, 1.0]);
            surf.fill_rect(Rect::new(70, 65, 130, 90), &[0.1, 0.3, 0.9, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": false}, "airbrush": false}})).unwrap();
        s.execute("path.set", curved_path.clone()).unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": "work"})).unwrap();
    }

    // Stroke crossing and hugging the curved symmetry path with no finishing dabs: primary and
    // mirror arms produce unequal dab counts per push while their 20 px footprints overlap.
    let pts: Vec<[f64; 2]> = (0..=14).map(|i| [84.0 + i as f64 * 2.5, 22.0 + i as f64 * 4.2]).collect();
    let params = json!({
        "points": pts,
        "size": 20,
        "hardness": 100,
        "spacing": 25,
        "strength": 75,
        "fingerPainting": true,
    });
    let mut start = params.clone();
    start["points"] = json!([pts[0]]);
    let mut live = LiveDab::begin(&live_s, "paint.smudge", &start).unwrap();
    let layer_id = live_s.active().unwrap().active_layer.unwrap();
    for p in &pts[1..] {
        live.push(&[StrokePoint::new(p[0], p[1], 1.0)]).unwrap();
    }

    assert!(live.preview_rebuild_count() > 0, "fixture should exercise overlapping out-of-order preview rebuild");
    assert_eq!(live.symmetric_replay_count(), 0, "overlapping preview rebuild must not trigger full-stroke replays");

    replay_s.execute("paint.smudge", params.clone()).unwrap();
    let live_before_commit = live.doc.layer(layer_id).unwrap().surface().unwrap().read_region(live.doc.bounds());
    assert_eq!(live_before_commit, layer_pixels(&replay_s), "live.doc before offer_live_dab must match replay bit-for-bit so pixels do not change on release");

    live_s.offer_live_dab(live).unwrap();
    let res = live_s.execute("paint.smudge", params).unwrap();
    assert_eq!(res["fromLive"], true);
    assert_eq!(layer_pixels(&live_s), layer_pixels(&replay_s));
}
