//! #27010: Focus Area uses the 0.00..=7.50 `range` and 0.002..=0.100 `noise` scales with
//! independent automatic defaults, reports used values even when nothing is selected, rejects
//! out-of-range inputs, and selects the whole canvas at `range = 7.5`.

use super::*;

const W: i32 = 600;
const H: i32 = 400;
const SQUARE: Rect = Rect::new(200, 100, 400, 300);

/// The issue's 600 x 400 RGB 8-bit document: blurred, nearly flat light-grey noise Background with
/// a sharp 200 x 200 checkerboard (10 px cells, 8-bit levels 20 and 235) at `SQUARE`.
fn test_document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    let (uw, uh) = (W as usize, H as usize);
    let mut rng = photocraft_algo::segment::Rng::new(27010);
    let raw: Vec<f32> = (0..uw * uh).map(|_| 0.8 + 0.04 * rng.normal()).collect();
    let blurred = photocraft_algo::matting::box_mean(&photocraft_algo::matting::box_mean(&raw, uw, uh, 4), uw, uh, 4);
    s.edit("paint", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let n = surf.channels();
        let mut data = Vec::with_capacity(uw * uh * n);
        for y in 0..H {
            for x in 0..W {
                let v = if SQUARE.contains(x, y) {
                    if (x / 10 + y / 10) % 2 == 0 { 20.0 / 255.0 } else { 235.0 / 255.0 }
                } else {
                    blurred[y as usize * uw + x as usize].clamp(0.0, 1.0)
                };
                data.extend_from_slice(&[v, v, v, 1.0][..n]);
            }
        }
        surf.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// Bounding box and pixel count of canvas pixels selected at least half.
fn selection_stats(s: &Session) -> (Option<Rect>, usize) {
    let Some(sel) = s.active().unwrap().doc.selection.as_ref() else {
        return (None, 0);
    };
    let mut found: Option<Rect> = None;
    let mut count = 0usize;
    for y in 0..H {
        for x in 0..W {
            if sel.sample_channel(x, y, 0) >= 0.5 {
                let p = Rect::new(x, y, x + 1, y + 1);
                found = Some(found.map_or(p, |r| r.union(&p)));
                count += 1;
            }
        }
    }
    (found, count)
}

fn is_square(found: Option<Rect>) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 12;
    found.is_some_and(|r| near(r.x0, SQUARE.x0) && near(r.y0, SQUARE.y0) && near(r.x1, SQUARE.x1) && near(r.y1, SQUARE.y1))
}

#[test]
fn range_sweep_and_noise_interaction_on_test_document() {
    // Automatic range and noise select the square and report both values.
    let mut s = test_document();
    let auto_res = s.execute("select.focusArea", json!({})).unwrap();
    let auto_range = auto_res["range"].as_f64().expect("range in result");
    let auto_noise = auto_res["noise"].as_f64().expect("noise in result");
    assert!((0.0..=7.5).contains(&auto_range), "auto range {auto_range}");
    assert!((0.002..=0.1).contains(&auto_noise), "auto noise {auto_noise}");
    assert!(is_square(selection_stats(&s).0), "auto selection: {:?}", selection_stats(&s).0);

    // range 0 and 0.5 with automatic noise select nothing, and still report range and noise.
    for r in [0.0, 0.5] {
        let mut s = test_document();
        let res = s.execute("select.focusArea", json!({"range": r})).unwrap();
        assert_eq!(res["changed"], json!(false), "range {r}");
        assert_eq!(res["range"].as_f64(), Some(r), "range {r} echoed");
        assert_eq!(res["noise"].as_f64(), Some(auto_noise), "range {r} auto noise");
        assert_eq!(selection_stats(&s), (None, 0), "range {r} selects nothing");
    }

    // range 1..=6 with automatic noise select the square, and selected area is monotone across range.
    let mut prev_count = 0usize;
    for r in [0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.5] {
        let mut s = test_document();
        let res = s.execute("select.focusArea", json!({"range": r})).unwrap();
        assert_eq!(res["range"].as_f64(), Some(r));
        assert_eq!(res["noise"].as_f64(), Some(auto_noise));
        let (bbox, count) = selection_stats(&s);
        assert!(count >= prev_count, "monotone at range {r}: {count} < {prev_count}");
        prev_count = count;
        if (1.0..=6.0).contains(&r) {
            assert!(is_square(bbox), "range {r} selects square: {bbox:?}");
        }
        if r == 7.5 {
            assert_eq!(bbox, Some(Rect::new(0, 0, W, H)), "range 7.5 selects whole canvas");
            assert_eq!(count, (W * H) as usize, "range 7.5 selects every pixel");
        }
    }

    // range 5.25 with noise 0.05 selects the whole canvas.
    let mut s = test_document();
    let res = s.execute("select.focusArea", json!({"range": 5.25, "noise": 0.05})).unwrap();
    assert_eq!(res["range"].as_f64(), Some(5.25));
    assert_eq!(res["noise"].as_f64(), Some(0.05));
    let (bbox, count) = selection_stats(&s);
    assert_eq!(bbox, Some(Rect::new(0, 0, W, H)), "range 5.25 + noise 0.05 selects whole canvas");
    assert_eq!(count, (W * H) as usize);
}

#[test]
fn range_and_noise_default_independently_and_report_when_nothing_found() {
    let mut s = test_document();
    let both_auto = s.execute("select.focusArea", json!({})).unwrap();
    let auto_range = both_auto["range"].as_f64().unwrap();
    let auto_noise = both_auto["noise"].as_f64().unwrap();

    // Only range given -> noise is automatic.
    let mut s = test_document();
    let only_range = s.execute("select.focusArea", json!({"range": 2.5})).unwrap();
    assert_eq!(only_range["range"].as_f64(), Some(2.5));
    assert_eq!(only_range["noise"].as_f64(), Some(auto_noise));

    // Only noise given -> range is automatic.
    let mut s = test_document();
    let only_noise = s.execute("select.focusArea", json!({"noise": 0.02})).unwrap();
    assert_eq!(only_noise["range"].as_f64(), Some(auto_range));
    assert_eq!(only_noise["noise"].as_f64(), Some(0.02));

    // Empty layer: selects nothing, reports empty-layer automatic values (3.00 and 0.005).
    let mut s = test_document();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty_res = s.execute("select.focusArea", json!({})).unwrap();
    assert_eq!(empty_res["changed"], json!(false));
    assert_eq!(empty_res["range"].as_f64(), Some(3.0));
    assert_eq!(empty_res["noise"].as_f64(), Some(0.005));

    // Plain group: selects nothing, reports range and noise.
    let mut s = test_document();
    s.execute("layer.new.group", json!({})).unwrap();
    let group_res = s.execute("select.focusArea", json!({})).unwrap();
    assert_eq!(group_res["changed"], json!(false));
    assert_eq!(group_res["range"].as_f64(), Some(3.0));
    assert_eq!(group_res["noise"].as_f64(), Some(0.005));
}

#[test]
fn out_of_range_and_invalid_values_return_errors_without_clamping() {
    let invalid = [
        json!({"range": -0.01}),
        json!({"range": 7.51}),
        json!({"range": true}),
        json!({"range": "3.5"}),
        json!({"noise": 0.0}),
        json!({"noise": 0.0019}),
        json!({"noise": 0.101}),
        json!({"noise": [0.01]}),
        json!({"noise": "0.01"}),
    ];
    for params in invalid {
        let mut s = test_document();
        let before_steps = s.active().unwrap().history.past_len();
        let err = s.execute("select.focusArea", params.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{params}: got {err:?}");
        assert_eq!(selection_stats(&s), (None, 0), "{params}: selection unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), before_steps, "{params}: history unchanged");
    }

    // Exact boundary values are accepted.
    for params in [json!({"range": 0.0, "noise": 0.002}), json!({"range": 7.5, "noise": 0.1})] {
        let mut s = test_document();
        s.execute("select.focusArea", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    }
}

#[test]
fn an_invalid_value_leaves_a_floating_selection_floating() {
    for params in [json!({"range": -0.01}), json!({"range": 7.51}), json!({"noise": 0.0019}), json!({"noise": 0.101}), json!({"noise": "0.01"})] {
        let mut s = test_document();
        s.execute("select.rect", json!({"x": 220, "y": 120, "width": 40, "height": 40})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        let before_steps = s.active().unwrap().history.past_len();
        let err = s.execute("select.focusArea", params.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{params}: got {err:?}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{params}: the piece still floats");
        assert_eq!(s.active().unwrap().history.past_len(), before_steps, "{params}: history unchanged");
    }
}

#[test]
fn null_range_or_noise_counts_as_omitted() {
    let mut s = test_document();
    let auto = s.execute("select.focusArea", json!({})).unwrap();
    let auto_sel = selection_stats(&s);
    for params in [json!({"range": null}), json!({"noise": null}), json!({"range": null, "noise": null})] {
        let mut s = test_document();
        let res = s.execute("select.focusArea", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(res["range"], auto["range"], "{params}: automatic range");
        assert_eq!(res["noise"], auto["noise"], "{params}: automatic noise");
        assert_eq!(selection_stats(&s), auto_sel, "{params}: same selection as omitted keys");
    }
    // A null next to a given value leaves the given value in force.
    let mut s = test_document();
    let res = s.execute("select.focusArea", json!({"range": null, "noise": 0.02})).unwrap();
    assert_eq!(res["range"], auto["range"]);
    assert_eq!(res["noise"].as_f64(), Some(0.02));
}

#[test]
fn opaque_default_only_layer_is_not_treated_as_empty() {
    // A tile-free surface with an opaque white default (as an imported Background) reaches the algorithm.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
    s.edit("tile-free white default", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0]);
        assert!(surf.content_bounds().is_empty(), "fixture starts tile-free");
        Ok(())
    })
    .unwrap();
    let before_steps = s.active().unwrap().history.past_len();
    let res = s.execute("select.focusArea", json!({"range": 7.5})).unwrap();
    assert_eq!(res["selected"], json!(true));
    assert_eq!(res["changed"], json!(true));
    assert_eq!(selection_stats(&s), (Some(Rect::new(0, 0, W, H)), (W * H) as usize));
    assert_eq!(s.active().unwrap().history.past_len(), before_steps + 1);
}

#[test]
fn empty_layer_stays_noop_at_max_range_unless_sampling_all_layers() {
    for (params, expected_range, expected_noise) in [(json!({"range": 7.5}), 7.5, 0.005), (json!({"range": 5.25, "noise": 0.05}), 5.25, 0.05)] {
        let mut s = test_document();
        s.execute("layer.new.layer", json!({})).unwrap();
        let before_steps = s.active().unwrap().history.past_len();
        let res = s.execute("select.focusArea", params.clone()).unwrap();
        assert_eq!(res["selected"], json!(false), "{params}");
        assert_eq!(res["changed"], json!(false), "{params}");
        assert_eq!(res["range"].as_f64(), Some(expected_range), "{params}");
        assert_eq!(res["noise"].as_f64(), Some(expected_noise), "{params}");
        assert_eq!(selection_stats(&s), (None, 0), "{params}: selection unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), before_steps, "{params}: history unchanged");
    }

    // With sampleAllLayers: true, composite sampling is preserved at max range.
    let mut s = test_document();
    s.execute("layer.new.layer", json!({})).unwrap();
    let before_steps = s.active().unwrap().history.past_len();
    let res = s.execute("select.focusArea", json!({"range": 7.5, "sampleAllLayers": true})).unwrap();
    assert_eq!(res["selected"], json!(true));
    assert_eq!(res["changed"], json!(true));
    assert_eq!(res["range"].as_f64(), Some(7.5));
    assert_eq!(selection_stats(&s), (Some(Rect::new(0, 0, W, H)), (W * H) as usize));
    assert_eq!(s.active().unwrap().history.past_len(), before_steps + 1);
}

#[test]
fn command_spec_documents_new_scales_and_auto_defaults() {
    let spec = specs().into_iter().find(|s| s.id == "select.focusArea").expect("select.focusArea spec");
    assert!(spec.params.contains("0..=7.5"), "params: {}", spec.params);
    assert!(spec.params.contains("0.002..=0.1"), "params: {}", spec.params);
    assert!(spec.params.contains("auto"), "params: {}", spec.params);
}
