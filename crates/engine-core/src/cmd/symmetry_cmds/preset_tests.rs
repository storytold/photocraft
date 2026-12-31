use super::*;
use photocraft_paint::symmetry::diagonal_start_angle;

fn session(depth: u8, mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":81,"height":61,"depth":depth,"mode":mode,"background":"white"})).unwrap();
    s
}
#[test]
fn presets_validate_atomically_and_leave_document_paths_and_history_untouched() {
    let mut s = session(8, "rgb");
    s.execute("path.set", json!({"name":"work","path":{"subpaths":[{"knots":[[2,3],[9,15]]}]}})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let revision = s.active().unwrap().revision;
    for mode in SymmetryMode::ALL {
        s.execute("paint.setSymmetry", json!({"mode":mode.id()})).unwrap();
        let p = s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap();
        assert_eq!(p.center, [40.5, 30.5]);
        // Diagonal starts on the 81×61 canvas' own diagonal, so its stored turn is the difference
        // to the 45° line `directions` starts from; the other modes start at their own angle.
        let start = if mode == SymmetryMode::Diagonal { (diagonal_start_angle([81, 61]).unwrap() - 45.0).rem_euclid(360.0) } else { 0.0 };
        assert!((p.rotation - start).abs() < 1.0e-9, "{mode:?} starts where its mode starts: {}", p.rotation);
        assert_eq!(crate::inspect::document(s.active().unwrap())["symmetry"]["mode"], mode.id());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!((s.active().unwrap().history.past_len(), s.active().unwrap().revision), (history, revision));
    }
    s.execute("paint.setSymmetry", json!({"mode":"dual","center":[17,29],"rotation":45})).unwrap();
    let original = s.active().unwrap().symmetry.clone();
    for bad in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"mode":"spiral"}),
        json!({"mode":7}),
        json!({"mode":"dual","center":[1]}),
        json!({"mode":"dual","center":[1,2,3]}),
        json!({"mode":"dual","center":null}),
        json!({"mode":"dual","center":["x",2]}),
        json!({"mode":"dual","center":[1e8,0]}),
        json!({"mode":"dual","rotation":"x"}),
        json!({"mode":"dual","rotation":null}),
        json!({"mode":"mandala","axes":1}),
        json!({"mode":"mandala","axes":2}),
        json!({"mode":"mandala","axes":11}),
        json!({"mode":"mandala","axes":-5}),
        json!({"mode":"mandala","axes":5.5}),
        json!({"mode":"mandala","axes":"5"}),
        json!({"mode":"mandala","axes":256}),
        json!({"mode":"radial","axes":1}),
        json!({"mode":"radial","axes":13}),
        json!({"mode":"radial","axes":"6"}),
    ] {
        assert!(s.execute("paint.setSymmetry", bad).is_err());
        assert_eq!(s.active().unwrap().symmetry, original);
        assert_eq!(s.active().unwrap().doc, before);
    }
    s.execute("paint.setSymmetry", json!({"mode":"dual"})).unwrap();
    assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().center, [40.5, 30.5]);
    s.execute("paint.symmetryFromPath", json!({"name":"work"})).unwrap();
    assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().path_source(), Some("work"));
    s.execute("paint.symmetryDisable", json!({})).unwrap();
    assert!(crate::inspect::document(s.active().unwrap())["symmetry"].is_null());
    s.execute("paint.setSymmetry", json!({"mode":"vertical"})).unwrap();
    s.execute("file.new", json!({"width":10,"height":20})).unwrap();
    assert!(s.active().unwrap().symmetry.is_none());
    assert!(s.set_active(0));
    assert!(s.active().unwrap().symmetry.is_some());
    let mut empty = crate::session();
    assert!(!empty.is_enabled("paint.setSymmetry"));
    assert!(empty.execute("paint.setSymmetry", json!({"mode":"vertical"})).is_err());
}

#[test]
fn a_turned_diagonal_keeps_the_turn_it_was_given() {
    // Transform Symmetry reads the stored turn back out and sends it in again; re-folding the
    // canvas angle on that round trip would drift the axis every time the panel commits.
    let mut s = session(8, "rgb");
    let turn = |s: &Session| s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().rotation;
    s.execute("paint.setSymmetry", json!({"mode":"diagonal"})).unwrap();
    let started = turn(&s);
    s.execute("paint.setSymmetry", json!({"mode":"diagonal","rotation":started})).unwrap();
    assert!((turn(&s) - started).abs() < 1.0e-9, "sending the stored turn back keeps the axis put: {started} -> {}", turn(&s));
    s.execute("paint.setSymmetry", json!({"mode":"diagonal","rotation":30.0})).unwrap();
    assert!((turn(&s) - 30.0).abs() < 1.0e-9, "a named turn means what it meant before: {}", turn(&s));
}

#[test]
fn radial_and_mandala_counts_round_trip_through_params_and_inspect() {
    let mut s = session(8, "rgb");
    s.execute("paint.setSymmetry", json!({"mode":"mandala","axes":5,"rotation":12,"center":[40,30]})).unwrap();
    let info = crate::inspect::document(s.active().unwrap())["symmetry"].clone();
    assert_eq!((info["mode"].as_str(), info["axes"].as_u64(), info["rotation"].as_f64()), (Some("mandala"), Some(5), Some(12.0)));
    s.execute("paint.setSymmetry", json!({"mode":"mandala","rotation":30,"center":[40,30]})).unwrap();
    assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().axes, 5, "omitting axes keeps the current count");
    s.execute("paint.setSymmetry", json!({"mode":"vertical"})).unwrap();
    assert!(crate::inspect::document(s.active().unwrap())["symmetry"].get("axes").is_none());
    s.execute("paint.setSymmetry", json!({"mode":"mandala","center":[40,30]})).unwrap();
    assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().axes, 3, "a new Mandala starts at the measured default");
    s.execute("paint.setSymmetry", json!({"mode":"radial","axes":6,"center":[40,30]})).unwrap();
    let info = crate::inspect::document(s.active().unwrap())["symmetry"].clone();
    assert_eq!((info["mode"].as_str(), info["axes"].as_u64()), (Some("radial"), Some(6)));
}

/// A canvas edit turns Radial's spokes with the pixels and keeps them evenly spaced: only Dual's second axis is
/// perpendicular, so only Dual splits a non-uniform scale's difference.
#[test]
fn a_canvas_edit_turns_every_radial_spoke_by_the_same_angle() {
    let symmetry = PaintingSymmetry::Preset(PresetSymmetry::new(SymmetryMode::Radial, [40.0, 30.0], 0.0).unwrap().with_axes(6).unwrap(), None);
    let a = photocraft_geom::Affine { m: [2.0, 0.0, 0.0, 1.0, 0.0, 0.0] };
    let moved = symmetry.transform(&a).unwrap().preset().unwrap();
    assert_eq!(moved.axes, 6);
    let up = moved.directions()[0];
    assert!(up[0].abs() < 1e-9 && up[1] < 0.0, "the first spoke still points up after a horizontal stretch: {up:?}");
}

#[test]
fn saved_counts_drive_painting_without_changing_the_path_on_reactivation() {
    // Generated seven-spoke outlines, independent of the file's segment count.
    let radial = symmetry::RADIAL_SEGMENTS;
    for (mode, count, axes) in [
        (SymmetryMode::Radial, Some(0), *radial.start()),
        (SymmetryMode::Radial, Some(100), *radial.end()),
        (SymmetryMode::Radial, None, 7),
        (SymmetryMode::Mandala, Some(4), 4),
        (SymmetryMode::Mandala, Some(100), 7),
    ] {
        let mut s = session(8, "rgb");
        let outline = PresetSymmetry::new(mode, [40.0, 30.0], 0.0).unwrap().with_axes(7).unwrap();
        let path = preset_path(&outline, [81, 61]).unwrap();
        let symmetry = PathSymmetry { preset: Some(mode.id().into()), stored_count: count, active: true };
        let mut doc = (*s.active().unwrap().doc).clone();
        doc.paths.push(NamedPath { name: "Guide".into(), path, symmetry: Some(symmetry), psd_raw: None });
        s.add_document(doc, None);

        let current = |s: &Session| s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().axes;
        assert_eq!(current(&s), axes, "{mode:?} {count:?}");
        s.execute("paint.symmetryDisable", json!({})).unwrap();
        s.execute("paint.symmetryLastUsed", json!({})).unwrap();
        assert_eq!(current(&s), axes);
        assert_eq!(s.active().unwrap().doc.paths[0].symmetry.as_ref().unwrap().stored_count, count);
    }
}

#[test]
fn edits_and_transform_symmetry_keep_outline_when_stored_count_differs() {
    let radial = symmetry::RADIAL_SEGMENTS;
    let spoke_ends = |s: &Session| -> Vec<[f64; 2]> {
        s.active().unwrap().doc.paths[0]
            .path
            .subpaths
            .iter()
            .map(|sub| {
                let p = sub.knots.last().unwrap().anchor;
                [p.x, p.y]
            })
            .collect()
    };
    for (mode, count, axes) in [
        (SymmetryMode::Radial, Some(5), 5),
        (SymmetryMode::Radial, Some(0), *radial.start()),
        (SymmetryMode::Radial, Some(100), *radial.end()),
        (SymmetryMode::Mandala, Some(4), 4),
    ] {
        let mut s = session(8, "rgb");
        let outline = PresetSymmetry::new(mode, [40.0, 30.0], 0.0).unwrap().with_axes(7).unwrap();
        let path = preset_path(&outline, [81, 61]).unwrap();
        let symmetry = PathSymmetry { preset: Some(mode.id().into()), stored_count: count, active: true };
        let mut doc = (*s.active().unwrap().doc).clone();
        doc.paths.push(NamedPath { name: "Guide".into(), path, symmetry: Some(symmetry), psd_raw: None });
        s.add_document(doc, None);

        let before = spoke_ends(&s);
        assert_eq!(before.len(), 7);

        // Plain translation via Transform Symmetry moves the 7-spoke outline without replacing it.
        s.execute("paint.transformSymmetry", json!({"matrix": [1, 0, 0, 1, 10, 5]})).unwrap();
        let after_move = spoke_ends(&s);
        assert_eq!(after_move.len(), 7, "{mode:?} {count:?}: translation kept 7 spokes");
        for (a, b) in before.iter().zip(&after_move) {
            assert!((b[0] - (a[0] + 10.0)).abs() < 1e-6 && (b[1] - (a[1] + 5.0)).abs() < 1e-6, "{a:?} -> {b:?}");
        }
        assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().axes, axes);
        assert_eq!(s.active().unwrap().doc.paths[0].symmetry.as_ref().unwrap().stored_count, count);

        // Canvas crop (redraw_bound_path) also keeps the moved 7-spoke outline.
        s.execute("image.crop", json!({"x": 5, "y": 5, "width": 70, "height": 50})).unwrap();
        let after_crop = spoke_ends(&s);
        assert_eq!(after_crop.len(), 7, "{mode:?} {count:?}: crop kept 7 spokes");
        for (a, b) in after_move.iter().zip(&after_crop) {
            assert!((b[0] - (a[0] - 5.0)).abs() < 1e-6 && (b[1] - (a[1] - 5.0)).abs() < 1e-6, "{a:?} -> {b:?}");
        }
        assert_eq!(s.active().unwrap().symmetry.as_ref().unwrap().preset().unwrap().axes, axes);
        assert_eq!(s.active().unwrap().doc.paths[0].symmetry.as_ref().unwrap().stored_count, count);

        // Non-uniform stretch still squares up the axes when spokes leave even spacing.
        s.execute("paint.transformSymmetry", json!({"matrix": [2, 0, 0, 1, 0, 0]})).unwrap();
        assert_eq!(spoke_ends(&s).len(), usize::from(axes), "{mode:?} {count:?}: uneven stretch redraws at active axes");
    }
}
