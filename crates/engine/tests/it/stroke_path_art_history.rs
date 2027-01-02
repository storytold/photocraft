//! #29342: Stroke Path supports the Art History Brush (`"tool":"artHistoryBrush"`), including multi-subpath one-step
//! history, Simulate Pressure tapering without gaps, long and many-knot paths within the 4096-point cap, one source
//! for all subpaths, and layer/source refusals.

use photocraft_doc::Document;
use photocraft_engine::Session;
use serde_json::json;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn setup_session(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white", "depth": depth})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 200})).unwrap();
    s.execute("edit.fill", json!({"color": "#c83228"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    // History source defaults to state 1 (white), so stroking restores white strokes onto the red band.
    s
}

/// Vertical span `(y_min, y_max, height)` inside the red `0..200` band where strokes painted toward white.
fn changed_span(d: &Document, x: i32) -> Option<(i32, i32, usize)> {
    let surf = d.layers[0].surface().unwrap();
    let ys: Vec<i32> = (0..200).filter(|&y| surf.rgba(x, y)[2] > 0.2).collect();
    match (ys.first().copied(), ys.last().copied()) {
        (Some(lo), Some(hi)) => Some((lo, hi, (hi - lo + 1) as usize)),
        _ => None,
    }
}

#[test]
fn stroke_path_art_history_paints_loose_band_in_one_step_and_tapers_with_simulate_pressure() {
    let mut plain = setup_session(8);
    plain.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    let steps = plain.active().unwrap().history.past_len();
    plain
        .execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "hardness": 100, "area": 50, "tolerance": 0, "style": "tightShort", "seed": 7}))
        .unwrap();
    assert_eq!(plain.active().unwrap().history.past_len(), steps + 1, "one history state");
    assert_eq!(plain.active().unwrap().history.undo_label(), Some("Stroke Path"));

    // Loose band extends well past the 20 px brush tip and covers the whole path without gaps.
    let mut total_height = 0usize;
    for x in (50..=350).step_by(25) {
        let span = changed_span(doc(&plain), x).unwrap_or_else(|| panic!("gap in band at x={x}"));
        total_height = total_height.max(span.2);
    }
    assert!(total_height > 40, "expected Art History band wider than 20px tip, got max span {total_height}");

    // Several subpaths still record one "Stroke Path" history step.
    let mut multi = setup_session(8);
    multi
        .execute(
            "path.set",
            json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [200, 100]]}, {"closed": false, "knots": [[200, 100], [350, 100]]}]}}),
        )
        .unwrap();
    let steps_multi = multi.active().unwrap().history.past_len();
    multi
        .execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "hardness": 100, "area": 50, "tolerance": 0, "style": "tightShort", "seed": 7}))
        .unwrap();
    assert_eq!(multi.active().unwrap().history.past_len(), steps_multi + 1);
    assert_eq!(multi.active().unwrap().history.undo_label(), Some("Stroke Path"));

    // Simulate Pressure tapers both ends compared to the middle even with pressureSize omitted/false on starting brush.
    let mut sim = setup_session(8);
    sim.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    sim.execute(
        "path.stroke",
        json!({"tool": "artHistoryBrush", "size": 20, "hardness": 100, "area": 50, "tolerance": 0, "style": "tightShort", "seed": 7, "simulatePressure": true}),
    )
    .unwrap();
    let height = |x| changed_span(doc(&sim), x).unwrap_or_else(|| panic!("gap in tapered band at x={x}")).2;
    for x in 50..=350 {
        height(x);
    }
    let (start, mid, end) = (height(50), height(200), height(350));
    assert!(start < mid && end < mid, "expected Simulate Pressure to taper ends: start={start}, mid={mid}, end={end}");
}

/// A path shorter than the distance between two stroke starts, with the pressure 0 at both its ends.
#[test]
fn stroke_path_art_history_paints_a_short_path_with_simulate_pressure() {
    for length in [0.5, 8.0] {
        let mut s = setup_session(8);
        s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[100, 100], [100.0 + length, 100]]}]}})).unwrap();
        s.execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "hardness": 100, "seed": 7, "simulatePressure": true})).unwrap();
        assert!((80..130).any(|x| changed_span(doc(&s), x).is_some()), "a {length} px path painted nothing");
    }
}

/// More knots than the brush takes points: simplifying them keeps the one far corner of a closed path.
#[test]
fn stroke_path_art_history_keeps_a_distant_corner_of_a_closed_path_with_many_knots() {
    for simulate in [false, true] {
        let mut s = setup_session(8);
        let mut knots: Vec<[f64; 2]> = (0..4095).map(|i| [50.0 + f64::from(i) * 0.01, 50.0]).collect();
        knots.push([350.0, 150.0]);
        s.execute("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        s.execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "hardness": 100, "seed": 7, "simulatePressure": simulate})).unwrap();
        // Both legs to the corner pass about (220, 100), far from the knots' cluster.
        let span = changed_span(doc(&s), 220).expect("the leg to the distant corner is painted");
        assert!(span.0 < 130 && span.1 > 70, "simulate {simulate}: {span:?}");
    }
}

/// An explicit redo state is the source of every subpath, although the first one's step discards it.
#[test]
fn stroke_path_art_history_keeps_its_source_across_subpaths() {
    let mut s = setup_session(8);
    s.execute(
        "path.set",
        json!({"path": {"subpaths": [{"closed": false, "knots": [[40, 60], [90, 60]]}, {"closed": false, "knots": [[300, 140], [350, 140]]}]}}),
    )
    .unwrap();
    s.execute("edit.fill", json!({"color": "#2030c0"})).unwrap();
    assert!(s.undo());
    let redo = s.active().unwrap().history.past_len() + 1;
    s.execute("path.stroke", json!({"tool": "artHistoryBrush", "state": redo, "size": 20, "hardness": 100, "seed": 7})).unwrap();
    let surf = doc(&s).layers[0].surface().unwrap();
    for (x, y) in [(60, 60), (320, 140)] {
        let [r, _, b, _] = surf.rgba(x, y);
        assert!(b > r, "({x}, {y}) takes the redo state's blue: red {r}, blue {b}");
    }
}

/// The brush refuses in its own command, after the floating selection would have dropped.
#[test]
fn a_refused_art_history_stroke_leaves_a_floating_selection_floating() {
    let mut s = setup_session(32);
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 15})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let err = s.execute("path.stroke", json!({"tool": "artHistoryBrush"})).unwrap_err().to_string();
    assert!(err.contains("32 bit"), "{err}");
    let st = s.active().unwrap();
    assert!(st.doc == before, "the piece was not dropped");
    assert_eq!(st.history.past_len(), history, "no History step");
    assert!(st.floating.is_some(), "the selection still floats");
}

#[test]
fn stroke_path_art_history_caps_long_simulated_paths_and_propagates_refusals() {
    // A long path (> 4096 px) with simulatePressure must not hit paint.artHistoryBrush's 4096-point limit.
    let mut long = Session::new();
    long.execute("file.new", json!({"width": 5000, "height": 60, "background": "white", "depth": 8})).unwrap();
    long.execute("edit.fill", json!({"color": "#c83228"})).unwrap();
    long.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[10, 30], [4990, 30]]}]}})).unwrap();
    long.execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 10, "area": 20, "simulatePressure": true, "seed": 1})).unwrap();

    // 32-bit RGB refuses Art History Brush and adds no history state.
    let mut f32_doc = setup_session(32);
    f32_doc.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    let before = f32_doc.active().unwrap().history.past_len();
    assert!(f32_doc.execute("path.stroke", json!({"tool": "artHistoryBrush"})).is_err());
    assert_eq!(f32_doc.active().unwrap().history.past_len(), before);

    // Parameter spec lists artHistoryBrush.
    let schema = photocraft_engine::commands::find("path.stroke").unwrap().params;
    assert!(schema.contains("artHistoryBrush"), "path.stroke schema should list artHistoryBrush: {schema}");
}

/// A stroke that paints nothing makes no History state, so it keeps the states Undo left to Redo.
#[test]
fn a_stroke_path_art_history_stroke_that_paints_nothing_keeps_the_redo_states() {
    let mut s = setup_session(8);
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    s.execute("edit.fill", json!({"color": "#2030c0"})).unwrap();
    let filled = doc(&s).layers[0].surface().unwrap().rgba(200, 100);
    assert!(s.undo());
    let (past, revision) = (s.active().unwrap().history.past_len(), s.active().unwrap().revision);
    let r = s.execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "opacity": 0, "seed": 7})).unwrap();
    assert!(r["damage"].is_null(), "nothing changed: {r}");
    let st = s.active().unwrap();
    assert_eq!((st.history.past_len(), st.revision), (past, revision), "no state, no change");
    assert!(st.history.can_redo(), "the redo states survive");
    assert!(s.redo());
    assert_eq!(doc(&s).layers[0].surface().unwrap().rgba(200, 100), filled, "Redo brings the fill back");
}

/// A stroke on a tolerance that holds every pixel back keeps its unchanged state.
#[test]
fn a_stroke_path_art_history_stroke_held_back_by_tolerance_adds_its_state() {
    let mut s = setup_session(8);
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[50, 100], [350, 100]]}]}})).unwrap();
    let past = s.active().unwrap().history.past_len();
    s.execute("path.stroke", json!({"tool": "artHistoryBrush", "size": 20, "tolerance": 100, "seed": 7})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
}

/// The pixels of the band the strokes paint, row by row.
fn band(s: &Session) -> Vec<[f32; 4]> {
    let surf = doc(s).layers[0].surface().unwrap();
    (0..200).flat_map(|y| (30..370).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect()
}

/// A recorded Stroke Path keeps the tip it painted with: replayed under a round live brush it paints the same
/// footprint as the flattened tip, which differs from the round one's.
#[test]
fn a_recorded_stroke_path_art_history_stroke_replays_with_its_tip() {
    let path = json!({"path": {"subpaths": [{"closed": false, "knots": [[60, 100], [340, 100]]}]}});
    let stroke = |live: serde_json::Value, recorded: Option<serde_json::Value>| {
        let mut s = setup_session(8);
        s.execute("path.set", path.clone()).unwrap();
        s.execute("tools.setBrush", json!({"brush": live})).unwrap();
        let mut p = json!({"tool": "artHistoryBrush", "size": 30, "hardness": 100, "area": 20, "seed": 7});
        if let Some(brush) = recorded {
            p["brush"] = brush;
        }
        s.execute("path.stroke", p).unwrap();
        band(&s)
    };
    let flat = json!({"roundness": 0.2, "angle": 90.0});
    let painted = stroke(flat.clone(), None);
    let replayed = stroke(json!({"roundness": 1.0, "angle": 0.0}), Some(flat));
    let round = stroke(json!({"roundness": 1.0, "angle": 0.0}), None);
    assert_ne!(painted, round, "the flattened tip paints another footprint than the round one");
    assert_eq!(replayed, painted, "the recorded tip paints what the live one did");
}
