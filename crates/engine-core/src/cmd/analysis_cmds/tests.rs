use super::*;
use photocraft_doc::{ColorMode, LayerContent, LayerId};

fn session(w: u32, h: u32, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": depth, "background": "white"})).unwrap();
    s
}

fn d(s: &Session) -> Arc<Document> {
    s.active().unwrap().doc.clone()
}

#[test]
fn failed_compound_restores_layer_target_history_and_journal() {
    let mut s = session(80, 60, 8);
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Selected"})).unwrap();
    let selected = s.active().unwrap().active_layer.unwrap();
    {
        let st = s.active_mut().unwrap();
        *st.selection_mut() = vec![background, selected];
        st.layer_anchor = Some(background);
        st.coalesce = Some("previous-gesture".into());
    }

    let st = s.active().unwrap();
    let prior_doc = st.doc.clone();
    let prior_history = st.history.past_len();
    let prior_channel_view = st.channel_view.clone();
    let prior_mask_targeted = s.tools.mask_targeted;
    let prior_journal = s.journal.len();
    let error = compound(&mut s, "Place Scale Marker", |s| -> Result<()> {
        // Mirrors a scale-bar creation followed by a failed type.create: the
        // inner command selects a new layer, which rollback must remove.
        s.execute("layer.new.layer", json!({"name": "Temporary Scale Bar"}))?;
        s.active_mut().unwrap().channel_view.target = crate::channel_cmds::ChannelTarget::LayerMask;
        s.sync_tools_mask_target();
        Err(bad("test", "synthetic second step failed"))
    })
    .unwrap_err();

    assert!(error.to_string().contains("synthetic second step failed"));
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&prior_doc, &st.doc), "the original document is restored");
    assert_eq!(st.history.past_len(), prior_history, "no undo step remains");
    assert_eq!(s.journal.len(), prior_journal, "no rolled-back command is journaled");
    assert_eq!(st.active_layer, Some(selected));
    assert_eq!(st.selected_layers, vec![background, selected]);
    assert_eq!(st.layer_anchor, Some(background));
    assert_eq!(st.channel_view, prior_channel_view);
    assert_eq!(s.tools.mask_targeted, prior_mask_targeted, "tool mask target follows the restored channel");
    assert_eq!(st.coalesce.as_deref(), Some("previous-gesture"));
    assert!(st.doc.layer(selected).is_some());

    // Subsequent ordinary commands target the original layer, not the
    // nonexistent scale bar.
    s.execute("layer.setProps", json!({"layer": selected.0, "visible": false})).unwrap();
    assert!(!s.active().unwrap().doc.layer(selected).unwrap().visible);
}

#[test]
fn failed_compound_preserves_a_clean_document() {
    let mut s = session(80, 60, 8);
    assert!(!s.active().unwrap().is_dirty());
    let prior_doc = d(&s);
    let error = compound(&mut s, "Place Scale Marker", |s| -> Result<()> {
        s.execute("layer.new.layer", json!({"name": "Temporary Scale Bar"}))?;
        Err(bad("test", "synthetic second step failed"))
    })
    .unwrap_err();
    assert!(error.to_string().contains("synthetic second step failed"));
    assert!(Arc::ptr_eq(&prior_doc, &d(&s)));
    assert!(!s.active().unwrap().is_dirty(), "a rolled-back edit does not need saving");
}

#[test]
fn record_measurements_refuses_an_area_too_large_to_measure() {
    // #933: with no selection the whole document is measured, and `width * height` overflowed
    // u32 on a legal 65536×65536 document, panicking inside `run`.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 65536, "height": 65536, "background": "transparent"})).unwrap();
    let err = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap_err();
    assert!(err.to_string().contains("too large to measure"), "{err}");
    assert!(s.analysis.log.is_empty());
    // A failed measurement does not use up a label: the next one is still "Measurement 1".
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    assert_eq!(r["rows"][0]["values"]["label"], "Measurement 1");
    assert_eq!(r["rows"][0]["values"]["area"], 400.0);
}

#[test]
fn a_misspelled_measurement_source_does_not_record_or_consume_a_label() {
    let mut s = session(20, 20, 8);
    // Auto would successfully use this selection if the misspelled key were ignored.
    s.execute("select.rect", json!({"x": 2, "y": 3, "width": 4, "height": 5})).unwrap();
    let date_time = "2026-10-01T00:00:00Z";
    let error = s.execute("image.analysis.recordMeasurements", json!({"soruce": "selection", "dateTime": date_time})).unwrap_err().to_string();
    assert!(error.contains("unknown parameter `soruce`"), "{error}");
    assert!(s.analysis.log.is_empty());

    let result = s.execute("image.analysis.recordMeasurements", json!({"source": "selection", "dateTime": date_time})).unwrap();
    assert_eq!(result["source"], "selection");
    assert_eq!(result["rows"][0]["values"]["label"], "Measurement 1");
    assert_eq!(result["rows"][0]["values"]["dateTime"], date_time);
    assert_eq!(result["rows"][0]["values"]["area"], 20.0);
    assert_eq!(s.analysis.log.len(), 1);
}

#[test]
fn misspelled_measurement_rows_cannot_fall_back_to_clearing_the_log() {
    let mut s = session(20, 20, 8);
    s.execute("select.rect", json!({"x": 2, "y": 3, "width": 4, "height": 5})).unwrap();
    let record = "image.analysis.recordMeasurements";
    let first = s.execute(record, json!({"dateTime": "first"})).unwrap();
    let second = s.execute(record, json!({"dateTime": "second"})).unwrap();
    let before = s.execute("measurementLog.list", json!({})).unwrap();
    let first_id = &first["rows"][0]["id"];

    let error = s.execute("measurementLog.delete", json!({"rwos": [first_id], "all": true})).unwrap_err().to_string();
    assert!(error.contains("unknown parameter `rwos`"), "{error}");
    assert_eq!(s.execute("measurementLog.list", json!({})).unwrap(), before);

    let result = s.execute("measurementLog.delete", json!({"rows": [first_id], "all": true})).unwrap();
    assert_eq!(result, json!({"deleted": 1, "remaining": 1}));
    assert_eq!(s.execute("measurementLog.list", json!({})).unwrap()["rows"], second["rows"]);
    assert_eq!(s.execute("measurementLog.delete", json!({"all": true})).unwrap(), json!({"deleted": 1, "remaining": 0}));
}

#[test]
fn measurement_scale_set_query_default_and_undo() {
    let mut s = session(50, 40, 8);
    let r = s.execute("image.analysis.setMeasurementScale", json!({})).unwrap();
    assert_eq!(r["default"], true);
    let r = s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 100, "logicalLength": 2.5, "units": "cm"})).unwrap();
    assert_eq!(r["factor"], 0.025);
    assert_eq!(r["text"], "100 pixels = 2.5000 cm");
    assert_eq!(d(&s).measurement.scale.units, "cm");
    assert!(s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 0})).is_err());
    assert!(s.execute("image.analysis.setMeasurementScale", json!({"units": " "})).is_err());
    assert!(s.execute("image.analysis.setMeasurementScale", json!({"preset": "bogus"})).is_err());
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "default"})).unwrap();
    assert!(d(&s).measurement.scale.is_default());
    assert!(s.undo());
    assert_eq!(d(&s).measurement.scale.units, "cm");
}

#[test]
fn features_area_perimeter_circularity() {
    // A 10×10 square and a 1-pixel horizontal bar of 5 pixels (two 4-connected features).
    let (w, h) = (30usize, 20usize);
    let mut mask = vec![false; w * h];
    for y in 2..12 {
        for x in 2..12 {
            mask[y * w + x] = true;
        }
    }
    for i in 0..5 {
        mask[5 * w + 20 + i] = true;
    }
    let gray: Vec<f32> = (0..w * h).map(|i| if i % 2 == 0 { 0.0 } else { 1.0 }).collect();
    let f = measure_features(&mask, &gray, w, h, (100, 200), 255.0);
    assert_eq!(f.len(), 2);
    assert_eq!(f[0].area, 100.0);
    assert_eq!(f[0].bounds, Rect::new(102, 202, 112, 212));
    // Straight edges and square corners exact: the pixel-edge outline.
    assert!((f[0].perimeter - 40.0).abs() < 1e-9, "{}", f[0].perimeter);
    assert!(f[0].circularity() > 0.75 && f[0].circularity() < 0.9);
    assert_eq!(f[0].gray_min, 0.0);
    assert_eq!(f[0].gray_max, 255.0);
    assert!((f[0].gray_mean - 127.5).abs() < 3.0);
    assert_eq!(f[0].histograms.iter().map(|h| h.iter().sum::<u64>()).collect::<Vec<_>>(), [100]);
    assert_eq!(f[1].area, 5.0);
    // A disc's circularity approaches 1.
    let (w, h) = (101usize, 101usize);
    let mask: Vec<bool> = (0..w * h).map(|i| ((i % w) as f64 - 50.0).hypot((i / w) as f64 - 50.0) <= 40.0).collect();
    let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 1.0);
    assert_eq!(f.len(), 1);
    // Digital discs read ≈0.89 (the 8-direction contour is ~5 % long), as in ImageJ.
    assert!(f[0].circularity() > 0.85, "{}", f[0].circularity());
    assert!((f[0].perimeter / (2.0 * std::f64::consts::PI * 40.0) - 1.0).abs() < 0.08, "{}", f[0].perimeter);
    assert!((f[0].gray_median - 0.5).abs() < 1e-4);
}

#[test]
fn measurement_log_uses_the_lower_middle_gray_sample_for_an_even_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    let background = s.active().unwrap().doc.background().unwrap().id;
    s.edit("Pixels", |doc, _| {
        doc.layer_mut(background).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 2, 1), &[0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.all", json!({})).unwrap();

    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let values = &r["rows"][0]["values"];
    assert_eq!(values["grayMedian"], values["grayMin"]);
    assert!(values["grayMean"].as_f64().unwrap() > values["grayMedian"].as_f64().unwrap());
}

#[test]
fn even_gray_median_is_the_lower_middle_sample_above_the_minimum() {
    let gray = [0_u8, 16, 240, 255].map(|value| f32::from(value) / 255.0);
    let features = measure_features(&[true; 4], &gray, 4, 1, (0, 0), 255.0);
    assert_eq!(features.len(), 1);
    assert_eq!(round4(features[0].gray_median), 16.0);
}

#[test]
fn a_hole_adds_nothing_to_the_perimeter_and_an_island_in_it_counts_its_own() {
    // #16523: a 6 × 6 ring around a 2 × 2 hole and a solid 8 × 4 rectangle both read 24 px and
    // circularity 0.698132 in the reference application.
    let (w, h) = (32usize, 24usize);
    let rect = |x: usize, y: usize, x0: usize, y0: usize, rw: usize, rh: usize| (x0..x0 + rw).contains(&x) && (y0..y0 + rh).contains(&y);
    let mask: Vec<bool> =
        (0..w * h).map(|i| (i % w, i / w)).map(|(x, y)| (rect(x, y, 4, 4, 6, 6) && !rect(x, y, 6, 6, 2, 2)) || rect(x, y, 16, 4, 8, 4)).collect();
    let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    assert_eq!(f.len(), 2);
    for f in &f {
        assert_eq!(f.area, 32.0);
        assert!((f.perimeter - 24.0).abs() < 1e-9, "{}", f.perimeter);
        assert!((f.circularity() - 0.698132).abs() < 1e-6, "{}", f.circularity());
    }
    // A 2 × 2 island in the middle of a 10 × 10 ring's 6 × 6 hole is a feature of its own, and
    // its outline faces the hole; the ring still counts only its outer edge.
    let (w, h) = (12usize, 12usize);
    let mask: Vec<bool> =
        (0..w * h).map(|i| (i % w, i / w)).map(|(x, y)| (rect(x, y, 1, 1, 10, 10) && !rect(x, y, 3, 3, 6, 6)) || rect(x, y, 5, 5, 2, 2)).collect();
    let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    assert_eq!(f.len(), 2);
    assert!((f[0].perimeter - 40.0).abs() < 1e-9, "{}", f[0].perimeter);
    assert!((f[1].perimeter - 8.0).abs() < 1e-9, "{}", f[1].perimeter);
    // A one-pixel hole: filling it leaves the outer outline, and so the perimeter, as it was.
    let rows = ["......", ".###..", ".#.#..", ".###..", "......"];
    let (w, h) = (6usize, 5usize);
    let mut mask: Vec<bool> = rows.iter().flat_map(|r| r.bytes().map(|b| b == b'#')).collect();
    let holed = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    mask[2 * w + 2] = true;
    let filled = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    assert_eq!((holed.len(), filled.len()), (1, 1));
    assert!((holed[0].perimeter - filled[0].perimeter).abs() < 1e-9, "{} vs {}", holed[0].perimeter, filled[0].perimeter);
}

#[test]
fn rectangle_perimeter_keeps_its_corners_and_a_staircase_its_diagonal() {
    // #16495: a 24 × 16 selection at (16, 16) on 160 × 120 reads 80 px and circularity 0.753982
    // in the reference application.
    let (w, h) = (160usize, 120usize);
    let mask: Vec<bool> = (0..w * h).map(|i| (16..40).contains(&(i % w)) && (16..32).contains(&(i / w))).collect();
    let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    assert_eq!(f.len(), 1);
    assert!((f[0].perimeter - 80.0).abs() < 1e-9, "{}", f[0].perimeter);
    assert!((f[0].circularity() - 0.753982).abs() < 1e-6, "{}", f[0].circularity());
    // A one-pixel-thick bar is a rectangle too: its pixel-edge outline.
    let mask: Vec<bool> = (0..w * h).map(|i| (16..40).contains(&(i % w)) && i / w == 16).collect();
    let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
    assert!((f[0].perimeter - 50.0).abs() < 1e-9, "{}", f[0].perimeter);
    // Right triangles whose hypotenuse steps one or two pixels at a time: the steps stay
    // diagonal, so the perimeter stays near legs + hypotenuse, well short of the pixel-edge
    // outline 4 × 40; only the right angle is square.
    for step in [1, 2] {
        let (w, h) = (44usize, 44usize);
        let mask: Vec<bool> =
            (0..w * h).map(|i| (2..42).contains(&(i % w)) && (2..42).contains(&(i / w)) && (i % w - 2) / step <= (i / w - 2) / step).collect();
        let f = measure_features(&mask, &vec![0.5; w * h], w, h, (0, 0), 255.0);
        let ideal = 80.0 + 40.0 * std::f64::consts::SQRT_2;
        assert!((f[0].perimeter / ideal - 1.0).abs() < 0.1, "step {step}: {} vs {ideal}", f[0].perimeter);
    }
}

#[test]
fn record_selection_rows_respect_scale_and_data_points() {
    for depth in [8, 16, 32] {
        let mut s = session(64, 48, depth);
        s.execute("select.all", json!({})).unwrap_or_default();
        s.execute("select.deselect", json!({})).unwrap_or_default();
        // Two separate rectangles.
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
        s.execute("select.rect", json!({"x": 30, "y": 20, "width": 20, "height": 5, "mode": "add"})).unwrap();
        s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 2, "logicalLength": 1, "units": "mm"})).unwrap();
        let r = s.execute("image.analysis.recordMeasurements", json!({"dateTime": "2026-10-01T00:00:00Z"})).unwrap();
        assert_eq!(r["source"], "selection");
        let rows = r["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "summary + 2 features");
        let sum = &rows[0]["values"];
        assert_eq!(sum["count"], 2);
        assert_eq!(sum["area"], (100.0 + 100.0) * 0.25);
        assert_eq!(sum["scaleUnits"], "mm");
        assert_eq!(sum["source"], "Selection");
        // White background: gray max reads as white in the depth's range.
        let white = match depth {
            8 => 255.0,
            16 => 32768.0,
            _ => 1.0,
        };
        assert!((sum["grayMean"].as_f64().unwrap() - white).abs() < white * 0.01, "{depth}: {sum}");
        assert_eq!(rows[1]["values"]["label"], "Feature 1");
        assert_eq!(rows[2]["values"]["width"], 10.0);
        assert_eq!(rows[2]["values"]["height"], 2.5);
    }
    // Data points filter the columns.
    let mut s = session(20, 20, 8);
    s.execute("image.analysis.selectDataPoints", json!({"selection": ["label", "area"]})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let v = r["rows"][0]["values"].as_object().unwrap();
    assert_eq!(v.keys().collect::<Vec<_>>(), ["area", "label"]);
    assert_eq!(v["area"], 400.0, "no selection: the whole image");
    let r = s.execute("image.analysis.selectDataPoints", json!({"selection": {"perimeter": true, "label": false}})).unwrap();
    assert_eq!(r["dataPoints"]["selection"], json!(["area", "perimeter"]));
    assert!(s.execute("image.analysis.selectDataPoints", json!({"ruler": ["area"]})).is_err());
    s.execute("image.analysis.selectDataPoints", json!({"reset": true})).unwrap();
    assert_eq!(s.analysis.data_points, DataPoints::default());
}

#[test]
fn ruler_protractor_and_record() {
    let mut s = session(100, 100, 8);
    let r = s.execute("image.analysis.rulerTool", json!({"start": [10, 50], "end": [40, 10]})).unwrap();
    let i = &r["info"];
    assert_eq!(i["l1"], 50.0);
    assert_eq!(i["w"], 30.0);
    assert_eq!(i["h"], -40.0);
    assert!((i["angle"].as_f64().unwrap() - 53.1301).abs() < 1e-3);
    // The ruler doesn't add history and doesn't dirty the document.
    assert_eq!(s.active().unwrap().history.past_len(), 0);
    assert!(!s.active().unwrap().is_dirty());
    // Protractor: a second arm straight down from the vertex.
    let r = s.execute("image.analysis.rulerTool", json!({"protractor": [10, 90]})).unwrap();
    assert!((r["info"]["angle"].as_f64().unwrap() - (180.0 - 36.8699)).abs() < 1e-3, "{r}");
    assert_eq!(r["info"]["l2"], 40.0);
    let r = s.execute("image.analysis.recordMeasurements", json!({})).unwrap();
    assert_eq!(r["rows"][0]["values"]["scaleFactor"], 1.0);
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({})).unwrap();
    assert_eq!(r["source"], "ruler");
    assert_eq!(r["rows"][0]["values"]["scaleFactor"], 4.0);
    assert_eq!(r["rows"][0]["values"]["length"], 22.5);
    assert_eq!(r["rows"][1]["values"]["length"], 12.5);
    assert_eq!(r["rows"][2]["values"]["length"], 10.0);
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 1e200, "logicalLength": 1e-110, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({})).unwrap();
    assert_eq!(r["rows"][0]["values"].get("scaleFactor"), Some(&Value::Null));
    assert!(s.execute("image.analysis.rulerTool", json!({"start": [1, 1]})).is_err());
    s.execute("image.analysis.rulerTool", json!({"clear": true})).unwrap();
    assert!(d(&s).measurement.ruler.is_none());
    assert!(!s.is_enabled("image.analysis.straightenLayer"));
}

#[test]
fn recording_a_protractor_logs_the_total_and_both_signed_legs() {
    let mut s = session(160, 120, 8);
    s.execute("image.analysis.rulerTool", json!({"start": [32, 64], "end": [72, 64], "protractor": [62, 104]})).unwrap();
    let recorded = s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();
    let log = s.execute("measurementLog.list", json!({})).unwrap();
    assert_eq!(recorded["rows"], log["rows"]);
    let rows = log["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["values"]["count"], 2);
    for (row, (length, angle)) in rows.iter().zip([(90.0, 53.130102), (40.0, 0.0), (50.0, -53.130102)]) {
        let values = &row["values"];
        assert_eq!(values["length"], length);
        assert!((values["angle"].as_f64().unwrap() - angle).abs() < 1e-6, "{values}");
    }
    for leg in &rows[1..] {
        assert!(leg["values"].get("count").is_none());
    }

    // Two perpendicular 50 px legs. With only Angle selected, neither lengths nor the summary count leak through.
    s.execute("image.analysis.selectDataPoints", json!({"ruler": ["angle"]})).unwrap();
    s.execute("image.analysis.rulerTool", json!({"start": [32, 64], "end": [72, 34], "protractor": [62, 104]})).unwrap();
    let angles = s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();
    let rows = angles["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, angle) in rows.iter().zip([90.0, 36.869898, -53.130102]) {
        assert_eq!(row["values"], json!({"angle": angle}));
    }
}

#[test]
fn an_invalid_imported_scale_has_no_log_factor() {
    let mut s = session(100, 100, 8);
    s.execute("image.analysis.rulerTool", json!({"start": [10, 50], "end": [40, 10]})).unwrap();
    // An imported document can bypass setMeasurementScale's validation.
    for (pixels, units) in [(20.0, 0.0), (0.0, 5.0), (-20.0, 5.0), (20.0, -5.0), (-20.0, -5.0), (1e-200, 1e200)] {
        let scale = &mut Arc::make_mut(s.active_mut().unwrap().doc_mut()).measurement.scale;
        scale.pixel_length = pixels;
        scale.logical_length = units;
        let r = s.execute("image.analysis.recordMeasurements", json!({})).unwrap();
        assert_eq!(r["rows"][0]["values"].get("scaleFactor"), Some(&Value::Null));
    }
}

#[test]
fn record_single_ruler_count_respects_selected_data_points() {
    let mut s = session(100, 100, 8);
    s.execute("image.analysis.rulerTool", json!({"start": [32, 64], "end": [62, 24]})).unwrap();
    s.execute("image.analysis.selectDataPoints", json!({"ruler": {"count": true}})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();
    assert_eq!(r["rows"].as_array().unwrap().len(), 1);
    assert_eq!(r["rows"][0]["values"]["count"], 1);
    assert_eq!(r["rows"][0]["values"]["length"], 50.0);

    s.execute("image.analysis.selectDataPoints", json!({"ruler": {"count": false}})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();
    assert!(r["rows"][0]["values"].get("count").is_none());
}

#[test]
fn inscribed_rect() {
    let (w, h) = inscribed(100.0, 50.0, 0.0);
    assert!((w - 100.0).abs() < 1e-9 && (h - 50.0).abs() < 1e-9);
    let (w, h) = inscribed(100.0, 100.0, std::f64::consts::FRAC_PI_4);
    assert!((w - 70.710678).abs() < 1e-4 && (h - 70.710678).abs() < 1e-4);
}

#[test]
fn count_groups_markers_and_undo() {
    let mut s = session(100, 100, 8);
    let r = s.execute("image.analysis.countTool", json!({})).unwrap();
    assert_eq!(r["total"], 0);
    let r = s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    assert_eq!(r["number"], 1);
    assert_eq!(r["groups"][0]["name"], "Count Group 1");
    s.execute("count.add", json!({"x": 20, "y": 20})).unwrap();
    s.execute("count.newGroup", json!({"name": "Cells", "color": "#00ff00"})).unwrap();
    let r = s.execute("count.add", json!({"x": 50, "y": 50})).unwrap();
    assert_eq!(r["activeGroup"], 1);
    assert_eq!(r["groups"][1]["count"], 1);
    assert_eq!(r["total"], 3);
    // Remove by position, move by index.
    s.execute("count.remove", json!({"x": 21, "y": 19})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[10.0, 10.0]]);
    s.execute("count.move", json!({"group": 0, "index": 0, "to": [12, 13]})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[0].points[0], [12.0, 13.0]);
    assert!(s.execute("count.remove", json!({"x": 90, "y": 90})).is_err());
    s.execute("count.setGroup", json!({"group": 0, "markerSize": 50, "labelSize": 20, "visible": false, "name": "Spots"})).unwrap();
    let g = &d(&s).measurement.count_groups[0];
    assert_eq!((g.marker_size, g.label_size, g.visible, g.name.as_str()), (10, 20, false, "Spots"));
    // Record counts (group 0 is hidden, so only group 1's visible marker is counted).
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "count"})).unwrap();
    assert_eq!(r["rows"][0]["values"]["count"], 1);
    s.execute("count.clear", json!({})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 1, "clears the active group only");
    s.execute("count.clear", json!({"group": "all"})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
    assert!(s.undo());
    assert_eq!(d(&s).measurement.count_total(), 1);
    s.execute("count.deleteGroup", json!({"group": 1})).unwrap();
    assert_eq!(d(&s).measurement.count_groups.len(), 1);
    assert_eq!(d(&s).measurement.active_count_group, 0);
    s.execute("count.setGroup", json!({"group": 0})).unwrap();
    assert!(s.execute("count.setGroup", json!({"group": 7})).is_err());
    assert!(s.execute("count.add", json!({"x": 1})).is_err());
}

#[test]
fn count_move_and_remove_validate_keys_and_keep_position_lookup_options() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    let before = s.execute("image.analysis.countTool", json!({})).unwrap();
    let history = s.active().unwrap().history.past_len();

    let err = s.execute("count.move", json!({"x": 10, "y": 10, "raduis": 12, "to": [13, 14]})).unwrap_err();
    assert!(err.to_string().contains("unknown parameter `raduis`"), "{err}");
    let err = s.execute("count.remove", json!({"index": 0, "gruop": 0})).unwrap_err();
    assert!(err.to_string().contains("unknown parameter `gruop`"), "{err}");
    assert_eq!(s.execute("image.analysis.countTool", json!({})).unwrap(), before);
    assert_eq!(s.active().unwrap().history.past_len(), history);

    s.execute("count.move", json!({"x": 20, "y": 10, "radius": 12, "group": 0, "to": [13, 14]})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[13.0, 14.0]]);
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[20.0, 10.0]]);
    s.execute("count.remove", json!({"x": 20, "y": 10, "radius": 9, "group": 0})).unwrap();
    assert!(d(&s).measurement.count_groups[0].points.is_empty());
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[20.0, 10.0]]);
    s.execute("count.remove", json!({"index": 0, "group": 1})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
}

#[test]
fn count_position_lookup_rejects_a_radius_that_is_not_a_number() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    let past = s.active().unwrap().history.past_len();
    // 4 px from the marker: inside the 6 px default, so a radius read as the default
    // (instead of rejected) would remove/move the marker and report success.
    for radius in [json!("0"), json!(true), json!([0]), json!({"px": 0}), json!(-1)] {
        let err = s.execute("count.remove", json!({"x": 14, "y": 10, "radius": radius.clone()})).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{radius}: {err}");
        assert!(err.to_string().contains("`radius`"), "{radius}: {err}");
    }
    let err = s.execute("count.move", json!({"x": 14, "y": 10, "radius": "0", "to": [20, 20]})).unwrap_err();
    assert!(matches!(err, EngineError::BadParams { .. }), "{err}");
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[10.0, 10.0]], "a rejected call changes nothing");
    assert_eq!(s.active().unwrap().history.past_len(), past);
    // Null still takes the default, as with `markerSize`/`labelSize`, and 0 is a real radius.
    s.execute("count.add", json!({"x": 30, "y": 10})).unwrap();
    s.execute("count.remove", json!({"x": 33, "y": 10, "radius": null})).unwrap();
    s.execute("count.remove", json!({"x": 10, "y": 10, "radius": 0})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
}

#[test]
fn count_position_lookup_rejects_a_group_that_is_not_a_whole_number() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    let past = s.active().unwrap().history.past_len();
    // Read as absent, a wrong-typed `group` would search every group and remove the
    // group-0 marker at the lookup point instead of rejecting the call.
    for group in [json!("0"), json!(-1), json!(0.0), json!(0.5), json!(true), json!([0]), json!({"index": 0})] {
        let err = s.execute("count.remove", json!({"x": 10, "y": 10, "group": group.clone()})).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{group}: {err}");
        assert!(err.to_string().contains("`group`"), "{group}: {err}");
    }
    let err = s.execute("count.move", json!({"x": 20, "y": 10, "group": "1", "to": [25, 10]})).unwrap_err();
    assert!(matches!(err, EngineError::BadParams { .. }), "{err}");
    // A group index too large for `usize` (or simply nonexistent) matches nothing.
    assert!(s.execute("count.remove", json!({"x": 10, "y": 10, "group": u64::MAX})).is_err());
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[10.0, 10.0]], "a rejected call changes nothing");
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[20.0, 10.0]]);
    assert_eq!(s.active().unwrap().history.past_len(), past);
    // A valid group still scopes the search: group 0 has no marker near (20, 10).
    assert!(s.execute("count.remove", json!({"x": 20, "y": 10, "group": 0})).is_err());
    // Null and absent still search every visible group.
    s.execute("count.remove", json!({"x": 10, "y": 10, "group": null})).unwrap();
    s.execute("count.remove", json!({"x": 20, "y": 10})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
}

#[test]
fn count_group_commands_reject_a_group_that_is_not_a_whole_number() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    let past = s.active().unwrap().history.past_len();
    // Read as absent, a wrong-typed `group` would retarget each call at the active group
    // (group 1): adding there, clearing it, deleting it, or renaming it.
    for group in [json!("0"), json!(-1), json!(0.0), json!(0.5), json!(true), json!([0]), json!({"index": 0})] {
        for (cmd, p) in [
            ("count.add", json!({"x": 30, "y": 10, "group": group.clone()})),
            ("count.clear", json!({"group": group.clone()})),
            ("count.deleteGroup", json!({"group": group.clone()})),
            ("count.setGroup", json!({"group": group.clone(), "name": "Nope"})),
        ] {
            let err = s.execute(cmd, p).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {group}: {err}");
            assert!(err.to_string().contains("`group`"), "{cmd} {group}: {err}");
        }
    }
    // `"all"` is `count.clear`'s alone; elsewhere it is just a wrong-typed group.
    for (cmd, p) in [
        ("count.add", json!({"x": 30, "y": 10, "group": "all"})),
        ("count.deleteGroup", json!({"group": "all"})),
        ("count.setGroup", json!({"group": "all", "name": "Nope"})),
    ] {
        let err = s.execute(cmd, p).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{cmd}: {err}");
        assert!(err.to_string().contains("`group`"), "{cmd}: {err}");
    }
    // An index naming no group — out of range, or too large for `usize` — is rejected too,
    // with each command's existing "no such … group" message.
    for group in [json!(2), json!(u64::MAX)] {
        for (cmd, p, want) in [
            ("count.add", json!({"x": 30, "y": 10, "group": group.clone()}), "no such group"),
            ("count.clear", json!({"group": group.clone()}), "no such count group"),
            ("count.deleteGroup", json!({"group": group.clone()}), "no such count group"),
            ("count.setGroup", json!({"group": group.clone(), "name": "Nope"}), "no such count group"),
        ] {
            let err = s.execute(cmd, p).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {group}: {err}");
            assert!(err.to_string().contains(want), "{cmd} {group}: {err}");
        }
    }
    let m = &d(&s).measurement;
    assert_eq!(m.count_groups.len(), 2, "a rejected call changes nothing");
    assert_eq!(m.active_count_group, 1);
    assert_eq!(m.count_groups[0].points, vec![[10.0, 10.0]]);
    assert_eq!(m.count_groups[1].points, vec![[20.0, 10.0]]);
    assert_eq!(m.count_groups[1].name, "Count Group 2");
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn count_group_commands_take_null_and_absent_as_the_active_group() {
    let mut s = session(100, 100, 8);
    // Null before any group exists still creates group zero, like an absent `group`.
    s.execute("count.add", json!({"x": 10, "y": 10, "group": null})).unwrap();
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    s.execute("count.add", json!({"x": 30, "y": 10, "group": null})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[20.0, 10.0], [30.0, 10.0]], "null adds to the active group");
    s.execute("count.setGroup", json!({"group": null, "name": "Active"})).unwrap();
    s.execute("count.setGroup", json!({"markerSize": 5})).unwrap();
    let m = &d(&s).measurement;
    assert_eq!((m.count_groups[0].name.as_str(), m.count_groups[1].name.as_str()), ("Count Group 1", "Active"));
    assert_eq!(m.count_groups[1].marker_size, 5);
    // Null and absent clear the active group only; `"all"` still clears every group.
    s.execute("count.clear", json!({"group": null})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[10.0, 10.0]]);
    assert!(d(&s).measurement.count_groups[1].points.is_empty());
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    s.execute("count.clear", json!({})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 1);
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    s.execute("count.clear", json!({"group": "all"})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
    // Null and absent delete the active group.
    s.execute("count.deleteGroup", json!({"group": null})).unwrap();
    assert_eq!(d(&s).measurement.count_groups.len(), 1);
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.deleteGroup", json!({})).unwrap();
    let m = &d(&s).measurement;
    assert_eq!((m.count_groups.len(), m.active_count_group), (1, 0));
}

#[test]
fn count_index_lookup_rejects_a_group_that_is_not_a_whole_number() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.newGroup", json!({})).unwrap();
    s.execute("count.add", json!({"x": 20, "y": 10})).unwrap();
    let past = s.active().unwrap().history.past_len();
    // Read as absent, a wrong-typed `group` would index into the active group (group 1)
    // and remove/move its marker instead of rejecting the call.
    for group in [json!("0"), json!(-1), json!(0.0), json!(true), json!([0]), json!({"index": 0})] {
        for (cmd, p) in
            [("count.remove", json!({"index": 0, "group": group.clone()})), ("count.move", json!({"index": 0, "group": group.clone(), "to": [25, 10]}))]
        {
            let err = s.execute(cmd, p).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {group}: {err}");
            assert!(err.to_string().contains("`group`"), "{cmd} {group}: {err}");
        }
    }
    for group in [json!(2), json!(u64::MAX)] {
        for (cmd, p) in
            [("count.remove", json!({"index": 0, "group": group.clone()})), ("count.move", json!({"index": 0, "group": group.clone(), "to": [25, 10]}))]
        {
            let err = s.execute(cmd, p).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {group}: {err}");
            assert!(err.to_string().contains("no such count group"), "{cmd} {group}: {err}");
        }
    }
    assert_eq!(d(&s).measurement.count_groups[0].points, vec![[10.0, 10.0]], "a rejected call changes nothing");
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[20.0, 10.0]]);
    assert_eq!(s.active().unwrap().history.past_len(), past);
    // Absent and null still index into the active group; a valid group still scopes it.
    s.execute("count.move", json!({"index": 0, "to": [25, 10]})).unwrap();
    assert_eq!(d(&s).measurement.count_groups[1].points, vec![[25.0, 10.0]]);
    s.execute("count.remove", json!({"index": 0, "group": null})).unwrap();
    s.execute("count.remove", json!({"index": 0, "group": 0})).unwrap();
    assert_eq!(d(&s).measurement.count_total(), 0);
}

#[test]
fn deleting_an_earlier_count_group_keeps_the_active_group() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    for _ in 0..3 {
        s.execute("count.newGroup", json!({})).unwrap();
    }
    s.execute("count.setGroup", json!({"group": 2})).unwrap();
    let r = s.execute("count.deleteGroup", json!({"group": 0})).unwrap();
    assert_eq!(r["activeGroup"], 1);
    assert_eq!(r["groups"][1]["name"], "Count Group 3");
    // A later group leaves the active index alone.
    let r = s.execute("count.deleteGroup", json!({"group": 2})).unwrap();
    assert_eq!(r["activeGroup"], 1);
    assert_eq!(r["groups"][1]["name"], "Count Group 3");
    // Deleting the active last group selects the new last group.
    let r = s.execute("count.deleteGroup", json!({})).unwrap();
    assert_eq!(r["activeGroup"], 0);
    assert_eq!(r["groups"][0]["name"], "Count Group 2");
}

#[test]
fn record_selection_preserves_small_calibrated_areas() {
    let mut s = session(160, 120, 8);
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 1, "height": 1})).unwrap();
    s.execute("select.rect", json!({"x": 40, "y": 40, "width": 4, "height": 4, "mode": "add"})).unwrap();

    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, area) in rows.iter().zip([17.0, 1.0, 16.0]) {
        assert_eq!(row["values"]["area"], area);
    }

    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 125, "logicalLength": 0.5, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["values"]["count"], 2);
    for (row, expected) in rows.iter().zip([0.000272, 0.000016, 0.000256]) {
        let area = row["values"]["area"].as_f64().unwrap();
        assert!((area - expected).abs() < 5e-7, "expected {expected} mm², got {area}");
    }
    for (row, size) in rows[1..].iter().zip([0.004, 0.016]) {
        assert_eq!(row["values"]["width"], size);
        assert_eq!(row["values"]["height"], size);
    }
}

#[test]
fn log_delete_and_csv_export() {
    let mut s = session(10, 10, 8);
    assert!(!s.is_enabled("measurementLog.delete"));
    s.execute("image.analysis.recordMeasurements", json!({"source": "selection", "dateTime": "t"})).unwrap();
    s.execute("image.analysis.rulerTool", json!({"start": [0, 0], "end": [3, 4]})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "ruler", "dateTime": "t"})).unwrap();
    let r = s.execute("measurementLog.list", json!({})).unwrap();
    assert_eq!(r["rows"].as_array().unwrap().len(), 2);
    let r = s.execute("measurementLog.export", json!({})).unwrap();
    let csv = r["csv"].as_str().unwrap();
    let mut lines = csv.lines();
    let header = lines.next().unwrap();
    assert!(header.starts_with("Label,Date and Time,Document,Source,Scale"));
    assert!(header.contains("Length") && header.contains("Gray Value (Mean)"));
    assert!(lines.next().unwrap().starts_with("Measurement 1,t,"));
    assert!(lines.next().unwrap().contains(",5.0,"), "{csv}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = std::env::temp_dir().join(format!("pc-log-{}.csv", std::process::id()));
        let r = s.execute("measurementLog.export", json!({"path": path.to_str().unwrap(), "rows": [2]})).unwrap();
        assert_eq!(r["rows"], 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2);
        let _ = std::fs::remove_file(path);
    }
    s.execute("measurementLog.delete", json!({"rows": [1]})).unwrap();
    assert_eq!(s.analysis.log.len(), 1);
    assert!(s.execute("measurementLog.delete", json!({})).is_err());
    s.execute("measurementLog.delete", json!({"all": true})).unwrap();
    assert!(s.analysis.log.is_empty());
    assert_eq!(csv_field(&json!("a,\"b\"")), "\"a,\"\"b\"\"\"");
}

#[test]
fn place_scale_marker_builds_one_group_in_one_step() {
    let mut s = session(400, 300, 8);
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": 50, "logicalLength": 1, "units": "cm"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let r = s.execute("image.analysis.placeScaleMarker", json!({"color": "black"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before + 1);
    // Nice length near width/5 = 80 px = 1.6 cm → 1 cm = 50 px.
    assert_eq!(r["label"], "1 cm");
    assert_eq!(r["pixels"], 50.0);
    let doc = d(&s);
    let g = doc.layers.last().unwrap();
    assert_eq!(g.name, "Measurement Scale Marker");
    let kids = g.children().unwrap();
    assert_eq!(kids.len(), 2, "bar + text");
    let bar = kids.iter().find(|l| l.name == "Marker Graphic").unwrap();
    let b = bar.surface().unwrap().content_bounds();
    assert_eq!(b.width(), 50);
    assert!(b.y1 < 300);
    // Without text, white, on top.
    let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 2, "displayText": false, "color": "white", "textPosition": "top"})).unwrap();
    assert_eq!(r["pixels"], 100.0);
    assert!(r["text"].is_null());
    assert!(s.execute("image.analysis.placeScaleMarker", json!({"length": 100})).is_err(), "wider than the image");
    assert!(s.execute("image.analysis.placeScaleMarker", json!({"color": "red"})).is_err());
    assert!(s.undo());
    assert!(s.undo());
    assert!(d(&s).layers.iter().all(|l| l.name != "Measurement Scale Marker"));
}

#[test]
fn place_scale_marker_lays_out_its_label_in_points_at_high_resolution() {
    // `fontSize` is in points and `type.create` renders it at resolution/72 px per point, but the
    // layout treated it as pixels: at 300 ppi a 12 pt label (50 px) overlapped the bar.
    for res in [72.0, 300.0] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 1200, "height": 900, "resolution": res, "background": "white"})).unwrap();
        let r = s.execute("image.analysis.placeScaleMarker", json!({"fontSize": 12, "textPosition": "bottom"})).unwrap();
        let bar_bottom = r["barRect"][3].as_f64().unwrap();
        let doc = d(&s);
        let Some(LayerContent::Text(t)) = doc.layer(LayerId(r["text"].as_u64().unwrap())).map(|l| &l.content) else { panic!("a type layer: {r}") };
        assert_eq!(t.size_pt, 12.0, "{res} ppi: type.create still gets points");
        let layout = photocraft_text::shared().lock().unwrap().layout(t, doc.resolution_dpi);
        let b = layout.bounds().expect("the label has a line");
        let ty = t.transform.m[5];
        let (top, bottom) = (f64::from(b[1]) + ty, f64::from(b[3]) + ty);
        assert!(top >= bar_bottom - 0.5, "{res} ppi: label top {top} overlaps the bar ending at {bar_bottom}: {r}");
        assert!(bottom <= 900.5, "{res} ppi: label bottom {bottom} stays on the canvas: {r}");
    }
}

#[test]
fn place_scale_marker_on_a_short_document_errors_without_panicking() {
    // A document under 8 px tall inverted the bar-height clamp and panicked (#932). Call `run`
    // directly too: dispatch would catch the panic and hide it behind a generic error.
    for (w, h, p) in [
        (100, 4, json!({})),
        (100, 1, json!({})),
        (100, 7, json!({"displayText": false, "textPosition": "top"})),
        (300_000, 3, json!({"fontSize": 1000})),
        (2, 7, json!({"length": 1})),
        (7, 7, json!({"length": 7, "fontSize": 1})),
    ] {
        let mut s = session(w, h, 8);
        let before = s.active().unwrap().history.past_len();
        let e = place_scale_marker(&mut s, &p).unwrap_err().to_string();
        assert!(e.contains("tall"), "{w}x{h}: {e}");
        let e = s.execute("image.analysis.placeScaleMarker", p.clone()).unwrap_err().to_string();
        assert!(!e.contains("internal error"), "{w}x{h}: {e}");
        assert_eq!(s.active().unwrap().history.past_len(), before, "{w}x{h}: nothing added");
        assert!(d(&s).layers.iter().all(|l| l.name != "Measurement Scale Marker"));
    }
    // Control: 8 px is the shortest that fits, and tall, narrow or roomy documents still get a
    // marker that lies on the canvas.
    for (w, h, p) in [(100, 8, json!({})), (100, 100, json!({})), (20, 4000, json!({})), (2, 8, json!({"length": 2}))] {
        let mut s = session(w, h, 8);
        let r = place_scale_marker(&mut s, &p).unwrap();
        let b: Vec<i64> = r["barRect"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        assert!(0 <= b[0] && b[0] < b[2] && b[2] <= i64::from(w), "{w}x{h}: bar on the canvas: {r}");
        assert!(0 <= b[1] && b[1] < b[3] && b[3] <= i64::from(h), "{w}x{h}: bar on the canvas: {r}");
        assert_eq!(s.active().unwrap().history.past_len(), 1);
        let doc = d(&s);
        let bar = doc.layers.last().unwrap().children().unwrap().iter().find(|l| l.name == "Marker Graphic").unwrap();
        assert_eq!(f64::from(bar.surface().unwrap().content_bounds().width()), r["pixels"].as_f64().unwrap(), "{w}x{h}");
    }
}

#[test]
fn analysis_info_and_cmyk_document() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 20, "mode": "cmyk", "background": "white"})).unwrap();
    assert_eq!(d(&s).mode, ColorMode::Cmyk);
    s.execute("count.add", json!({"x": 3, "y": 4})).unwrap();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    assert_eq!(r["rows"][0]["values"]["area"], 600.0);
    let r = s.execute("image.analysis.info", json!({})).unwrap();
    assert_eq!(r["count"]["total"], 1);
    assert_eq!(r["logRows"], 1);
}

#[test]
fn now_iso_shape() {
    let t = now_iso();
    assert_eq!(t.len(), 20, "{t}");
    assert!(t.ends_with('Z') && &t[4..5] == "-");
}

#[test]
fn count_set_group_takes_sizes_sent_as_whole_floats() {
    // The options bar sends `{"markerSize": 8.0, "labelSize": 20.0}`; `as_u64` read neither, so
    // the fields did nothing.
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.setGroup", json!({"markerSize": 8.0, "labelSize": 20.0})).unwrap();
    let g = &d(&s).measurement.count_groups[0];
    assert_eq!((g.marker_size, g.label_size), (8, 20));
    // Out-of-range whole numbers clamp, also huge ones that `as u32` would have wrapped.
    s.execute("count.setGroup", json!({"markerSize": 4_294_967_297u64, "labelSize": 1e300})).unwrap();
    let g = &d(&s).measurement.count_groups[0];
    assert_eq!((g.marker_size, g.label_size), (10, 72));
}

#[test]
fn count_set_group_rejects_sizes_that_are_not_whole_numbers() {
    let mut s = session(100, 100, 8);
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.setGroup", json!({"markerSize": 3, "labelSize": 12})).unwrap();
    let past = s.active().unwrap().history.past_len();
    for p in [
        json!({"markerSize": 8.5}),
        json!({"labelSize": 12.25}),
        json!({"markerSize": -2}),
        json!({"labelSize": -9.0}),
        json!({"markerSize": "8"}),
        json!({"labelSize": true}),
    ] {
        let err = s.execute("count.setGroup", p.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{p}: {err}");
    }
    let g = &d(&s).measurement.count_groups[0];
    assert_eq!((g.marker_size, g.label_size), (3, 12), "a rejected call changes nothing");
    assert_eq!(s.active().unwrap().history.past_len(), past);
}

#[test]
fn count_add_rejects_unknown_groups_without_changing_the_document() {
    for groups in [0, 1, 3] {
        for group in [(groups as u64).max(1), u64::MAX] {
            let mut s = session(10, 10, 8);
            for _ in 0..groups {
                s.execute("count.newGroup", json!({})).unwrap();
            }
            let before = d(&s);
            let history = s.active().unwrap().history.past_len();
            let journal = s.journal.len();
            let error = s.execute("count.add", json!({"x": 2, "y": 3, "group": group})).unwrap_err();
            assert!(error.to_string().contains("no such group"), "{error}");
            assert!(Arc::ptr_eq(&before, &d(&s)), "an invalid target must not create a group or add a marker");
            assert_eq!(s.active().unwrap().history.past_len(), history);
            assert_eq!(s.journal.len(), journal);
        }
    }
}

#[test]
fn count_add_keeps_first_group_creation_and_targets_the_requested_group() {
    let mut s = session(10, 10, 8);
    // Group zero can be requested before the first marker creates it.
    let r = s.execute("count.add", json!({"x": 2, "y": 3, "group": 0})).unwrap();
    assert_eq!(r["groups"][0]["points"], json!([[2.0, 3.0]]));
    s.execute("count.newGroup", json!({})).unwrap();
    let before = d(&s).measurement.clone();
    let history = s.active().unwrap().history.past_len();
    let r = s.execute("count.add", json!({"x": 4, "y": 5, "group": 0})).unwrap();
    assert_eq!(r["activeGroup"], 1);
    assert_eq!(r["groups"][0]["points"], json!([[2.0, 3.0], [4.0, 5.0]]));
    assert_eq!(r["groups"][1]["count"], 0);
    assert_eq!(s.active().unwrap().history.past_len(), history + 1);
    let after = d(&s).measurement.clone();
    assert!(s.undo());
    assert_eq!(d(&s).measurement, before);
    assert!(s.redo());
    assert_eq!(d(&s).measurement, after);
    // Omitting the group still uses the active group.
    let r = s.execute("count.add", json!({"x": 6, "y": 7})).unwrap();
    assert_eq!(r["groups"][1]["points"], json!([[6.0, 7.0]]));
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn iso_from_unix_matches_the_old_cycle_conversion_including_beyond_chrono() {
    use super::iso_from_unix;
    assert_eq!(iso_from_unix(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_from_unix(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(iso_from_unix(1_791_446_357), "2026-10-08T07:59:17Z");
    // Years past 9999 keep the plain zero-padded year (no `+`).
    assert_eq!(iso_from_unix(253_402_300_800), "10000-01-01T00:00:00Z");
    // Beyond chrono's year range the old hand-rolled code still converted; pin that output
    // (never the epoch) in both directions and at the i64 extremes.
    assert_eq!(iso_from_unix(10_000_000_000_000), "318857-05-20T17:46:40Z");
    assert_eq!(iso_from_unix(-10_000_000_000_000), "-314918-08-13T06:13:20Z");
    assert_eq!(iso_from_unix(i64::MAX), "292277026596-12-04T15:30:07Z");
    assert_eq!(iso_from_unix(i64::MIN), "-292277022657-01-27T08:29:52Z");
}

#[test]
fn csv_text_cells_that_read_as_formulas_are_neutralised() {
    for (cell, want) in [
        ("=1+1", "'=1+1"),
        ("@SUM(A1)", "'@SUM(A1)"),
        ("-2+3", "'-2+3"),
        ("+cmd|x", "'+cmd|x"),
        ("-5.5", "-5.5"),
        ("px", "px"),
        ("\n=1+1", "\"'\n=1+1\""),
        ("\u{ff1d}1+1", "'\u{ff1d}1+1"),
        ("\u{ff0b}1", "'\u{ff0b}1"),
        ("\u{ff20}SUM(A1)", "'\u{ff20}SUM(A1)"),
        (" =1+1", "' =1+1"),
        ("  -2+3", "'  -2+3"),
        (" -5.5", " -5.5"),
    ] {
        assert_eq!(csv_field(&json!(cell)), want, "{cell}");
    }
    assert_eq!(csv_field(&json!(-5.5)), "-5.5", "numbers are not text cells");
}

#[test]
fn geometric_features_match_full_measurements_without_gray() {
    let mask = [true, true, false, false, false, false, false, true, true];
    let gray = [0.2; 9];
    let full = measure_features(&mask, &gray, 3, 3, (4, 7), 255.0);
    let geometric = measure_features_impl(&mask, None, None, (3, 3), (4, 7), ColorMode::Grayscale, 255.0);
    assert_eq!(full.len(), 2);
    for (a, b) in full.iter().zip(&geometric) {
        assert_eq!(a.area, b.area);
        assert_eq!(a.perimeter, b.perimeter);
        assert_eq!(a.bounds, b.bounds);
        assert!(b.histograms.is_empty());
    }
}

/// A 4 x 4 transparent RGB document whose one layer is red at alpha 0.5, with nothing selected (so all of it is measured).
fn half_transparent_red() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "transparent"})).unwrap();
    let layer = d(&s).layers[0].id;
    s.edit("paint", |doc, _| {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 0.5]);
        Ok(())
    })
    .unwrap();
    s
}

/// The levels a merged PSD stores for red at alpha 0.5: matted against white, so green and blue read about half.
#[test]
fn channel_levels_matte_translucent_pixels_like_the_merged_psd() {
    let s = half_transparent_red();
    let doc = d(&s);
    let r = doc.bounds();
    let buf = photocraft_compose::render(&doc, r);
    let rendered = &buf.px;
    assert!(rendered.iter().all(|p| p[3] < 1.0), "the fixture is translucent");
    let planes = channel_levels(&doc, r, rendered).unwrap();
    // What the merged PSD export stores for each pixel: `pixels::matte` against white, encoded as it does.
    for plane in &planes[1..] {
        for (&l, p) in plane.iter().zip(rendered) {
            assert_eq!(l, (photocraft_io::pixels::matte(0.0, p[3], 1.0) * 255.0 + 0.5) as u8, "{plane:?}");
        }
        assert!(plane.iter().all(|&l| l > 100), "half transparent over white is mid-level, not black: {plane:?}");
    }
    assert!(planes[0][0] >= planes[1][0], "red stays at least as high as the matted green");
}

#[test]
fn recorded_histogram_of_a_translucent_selection_is_matted() {
    let mut s = half_transparent_red();
    let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let hists: Vec<Vec<u64>> = serde_json::from_value(r["rows"][0]["values"]["histogram"].clone()).unwrap();
    for (c, h) in hists.iter().enumerate().skip(1) {
        let at: Vec<usize> = h.iter().enumerate().filter(|(_, n)| **n > 0).map(|(l, _)| l).collect();
        assert_eq!(at.len(), 1, "channel {c}: one level");
        assert!(at[0] > 0, "channel {c} is not recorded as unmatted black");
    }
}

#[test]
fn channel_levels_do_not_depend_on_the_chunk_size() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 37, "height": 11, "background": "white"})).unwrap();
    let layer = d(&s).layers[0].id;
    s.edit("paint", |doc, _| {
        let surf = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        for (x, color) in [(2, [1.0, 0.0, 0.0, 1.0]), (12, [0.07, 0.63, 0.78, 0.6]), (25, [0.0, 0.0, 1.0, 1.0])] {
            surf.fill_rect(Rect::new(x, 1, x + 8, 10), &color);
        }
        Ok(())
    })
    .unwrap();
    for mode in [None, Some(("image.mode.cmyk", json!({"profile": "coated-cmyk"}))), Some(("image.mode.lab", json!({"profile": "lab-d50"})))] {
        if let Some((command, params)) = mode {
            s.execute(command, params).unwrap();
        }
        let doc = d(&s);
        let buf = photocraft_compose::render(&doc, doc.bounds());
        let rendered = &buf.px;
        let whole = channel_levels_in(&doc, rendered, rendered.len()).unwrap();
        for chunk in [1, 7, 64] {
            assert_eq!(channel_levels_in(&doc, rendered, chunk).unwrap(), whole, "mode {:?}, chunk {chunk}", doc.mode);
        }
        assert_eq!(whole.len(), if doc.mode == ColorMode::Cmyk { 4 } else { 3 });
        assert!(whole.iter().all(|p| p.len() == rendered.len()));
        assert!(whole.iter().any(|p| p.iter().any(|&l| l != p[0])), "{:?} is not flat", doc.mode);
    }
}

#[test]
fn eight_bit_selection_measurement_includes_level_127_and_excludes_126() {
    use photocraft_color::PixelFormat;
    use photocraft_raster::Surface;

    let make_session = |rows: [u8; 4]| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
        s.edit("selection", |doc, _| {
            let mut sel = Surface::new(PixelFormat::GRAY8);
            for (y, level) in rows.into_iter().enumerate() {
                sel.fill_rect(Rect::new(0, y as i32, 4, y as i32 + 1), &[f32::from(level) / 255.0]);
            }
            doc.selection = Some(sel);
            Ok(())
        })
        .unwrap();
        s
    };

    // Graded 4x4 mask (25, 127, 128, 128): includes rows 1..=3 -> area 12, bounds 4x3.
    let mut graded = make_session([25, 127, 128, 128]);
    graded.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let list = graded.execute("measurementLog.list", json!({})).unwrap();
    let row = &list["rows"][0]["values"];
    assert_eq!(row["count"].as_u64(), Some(1));
    assert_eq!(row["area"].as_f64(), Some(12.0));
    assert_eq!(row["width"].as_f64(), Some(4.0));
    assert_eq!(row["height"].as_f64(), Some(3.0));

    // Uniform level 127 is included (area 16).
    let mut at_127 = make_session([127, 127, 127, 127]);
    at_127.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let list_127 = at_127.execute("measurementLog.list", json!({})).unwrap();
    assert_eq!(list_127["rows"][0]["values"]["count"].as_u64(), Some(1));
    assert_eq!(list_127["rows"][0]["values"]["area"].as_f64(), Some(16.0));

    // Uniform level 126 stays below the feature cutoff: it logs a Count 0 row (#16508).
    let mut at_126 = make_session([126, 126, 126, 126]);
    at_126.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let list_126 = at_126.execute("measurementLog.list", json!({})).unwrap();
    assert_eq!(list_126["rows"][0]["values"]["count"].as_u64(), Some(0));
}

#[test]
fn transparent_pixels_bin_as_white_in_mixed_grayscale_selection() {
    use photocraft_color::PixelFormat;
    use photocraft_raster::Surface;

    let measure = |right_alpha: u8| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "background": "transparent"})).unwrap();
        s.edit("paint", |doc, _| {
            let mut surf = Surface::new(PixelFormat::GRAYA8);
            surf.fill_rect(Rect::new(0, 0, 4, 8), &[128.0 / 255.0, 1.0]);
            surf.fill_rect(Rect::new(4, 0, 8, 8), &[128.0 / 255.0, f32::from(right_alpha) / 255.0]);
            *doc.layers[0].surface_mut().unwrap() = surf;
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        s.execute("measurementLog.list", json!({})).unwrap()["rows"][0]["values"].clone()
    };

    // Right half alpha = 0: 8 samples in bin 128 and 8 in bin 255 (mean 191.5, density 3064).
    let zero = measure(0);
    assert_eq!(zero["area"].as_f64(), Some(16.0));
    assert!((zero["grayMean"].as_f64().unwrap() - 191.5).abs() < 1e-3, "{zero}");
    assert!((zero["integratedDensity"].as_f64().unwrap() - 3064.0).abs() < 1e-2, "{zero}");
    assert_eq!(zero["histogram"][0][0].as_u64(), Some(0));
    assert_eq!(zero["histogram"][0][128].as_u64(), Some(8));
    assert_eq!(zero["histogram"][0][255].as_u64(), Some(8));

    // Right half alpha = 1/255: all 16 samples stay in bin 128 (mean 128, density 2048).
    let one = measure(1);
    assert_eq!(one["area"].as_f64(), Some(16.0));
    assert!((one["grayMean"].as_f64().unwrap() - 128.0).abs() < 1e-3, "{one}");
    assert!((one["integratedDensity"].as_f64().unwrap() - 2048.0).abs() < 1e-2, "{one}");
    assert_eq!(one["histogram"][0][128].as_u64(), Some(16));
}

#[test]
fn measurement_log_counts_only_visible_count_groups() {
    let mut s = session(160, 120, 8);
    s.execute("image.analysis.selectDataPoints", json!({"reset": true})).unwrap();
    s.execute("count.newGroup", json!({"name": "Group A"})).unwrap();
    s.execute("count.add", json!({"x": 24, "y": 24})).unwrap();
    s.execute("count.add", json!({"x": 48, "y": 24})).unwrap();
    s.execute("count.newGroup", json!({"name": "Group B"})).unwrap();
    s.execute("count.add", json!({"x": 24, "y": 64})).unwrap();
    s.execute("count.setGroup", json!({"group": 0, "active": true})).unwrap();

    // Both groups visible -> Count 3.
    s.execute("image.analysis.recordMeasurements", json!({"source": "count"})).unwrap();
    // Hide Group A (2 markers) while active -> Count 1.
    s.execute("count.setGroup", json!({"group": 0, "visible": false})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "count"})).unwrap();
    // Hide Group B (1 marker) too -> Count 0 (row still appended).
    s.execute("count.setGroup", json!({"group": 1, "active": true, "visible": false})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "count"})).unwrap();

    let list = s.execute("measurementLog.list", json!({})).unwrap();
    let counts: Vec<Option<u64>> = list["rows"].as_array().unwrap().iter().map(|r| r["values"]["count"].as_u64()).collect();
    assert_eq!(counts, vec![Some(3), Some(1), Some(0)]);
    // Total stored markers still includes hidden groups.
    let info = s.execute("image.analysis.info", json!({})).unwrap();
    assert_eq!(info["count"]["total"].as_u64(), Some(3));
}

#[test]
fn corner_touching_selections_are_measured_as_separate_features() {
    for second in [(12, 12), (13, 13)] {
        let mut s = session(32, 32, 8);
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 4, "height": 4, "mode": "replace"})).unwrap();
        s.execute("select.rect", json!({"x": second.0, "y": second.1, "width": 4, "height": 4, "mode": "add"})).unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let list = s.execute("measurementLog.list", json!({})).unwrap();
        let rows = list["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "second square at {second:?}: summary + 2 features");
        assert_eq!(rows[0]["values"]["count"].as_u64(), Some(2));
        assert_eq!(rows[0]["values"]["area"].as_f64(), Some(32.0));
        assert_eq!(rows[1]["values"]["area"].as_f64(), Some(16.0));
        assert_eq!(rows[2]["values"]["area"].as_f64(), Some(16.0));
        assert_eq!(rows[1]["values"]["perimeter"], rows[2]["values"]["perimeter"], "symmetric squares must have equal perimeter");
    }
}

#[test]
fn measurement_uses_the_embedded_rgb_profile_for_gray_and_density() {
    // The bundled Dot Gain 20% profile is a gamma approximation. Its conversion should
    // be close to the reported measurements while still distinguishing the two source profiles.
    for (profile, expected) in [("srgb", 105.476562), ("prophoto-compat", 124.863281)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "background": "#808080"})).unwrap();
        s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
        s.execute("edit.colorSettings", json!({"workingGray": "dot-gain-20-compat"})).unwrap();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();

        let result = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let values = &result["rows"][0]["values"];
        let mean = values["grayMean"].as_f64().unwrap();
        let density = values["integratedDensity"].as_f64().unwrap();
        assert_eq!(values["area"], 256.0);
        assert!((mean - expected).abs() < 0.5, "{profile}: {values}");
        assert!((density / 256.0 - mean).abs() < 0.0001, "{profile}: {values}");
    }
}

#[test]
fn measurement_preserves_native_gray_and_uses_linear_gray_for_float_rgb() {
    let measure = |s: &mut Session| {
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 16})).unwrap();
        let result = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        result["rows"][0]["values"].clone()
    };

    let mut gray = crate::session();
    gray.execute("file.new", json!({"width": 48, "height": 32, "mode": "grayscale", "background": "white"})).unwrap();
    gray.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
    gray.edit("Set native gray samples", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        crate::pixels_mut(layer)?.fill_rect(Rect::new(8, 8, 32, 24), &[128.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let values = measure(&mut gray);
    assert_eq!(values["grayMean"], 128.0);
    assert!((values["integratedDensity"].as_f64().unwrap() - 384.0 * 128.0).abs() < 0.01, "{values}");

    let mut rgb = session(48, 32, 32);
    rgb.execute("edit.assignProfile", json!({"profile": "linear-srgb"})).unwrap();
    set_primary_stripes(&mut rgb, 0.5);
    let values = measure(&mut rgb);
    assert_eq!(values["area"], 384.0);
    assert!((values["grayMin"].as_f64().unwrap() - 0.030305).abs() < 0.0001, "{values}");
    assert!((values["grayMax"].as_f64().unwrap() - 0.358453).abs() < 0.0001, "{values}");
    assert!((values["integratedDensity"].as_f64().unwrap() - 64.0).abs() < 0.01, "{values}");
}

fn set_primary_stripes(s: &mut Session, level: f32) {
    s.edit("Set primary stripes", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        let surface = crate::pixels_mut(layer)?;
        for (channel, x) in [8, 16, 24].into_iter().enumerate() {
            let mut pixel = [0.0, 0.0, 0.0, 1.0];
            pixel[channel] = level;
            surface.fill_rect(Rect::new(x, 8, x + 8, 24), &pixel);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn measurement_converts_cmyk_and_lab_from_their_native_channels() {
    for mode in ["cmyk", "lab"] {
        let mut s = session(48, 32, 8);
        s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
        set_primary_stripes(&mut s, 1.0);
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 16})).unwrap();
        let measured = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let values = &measured["rows"][0]["values"];
        let mean = values["grayMean"].as_f64().unwrap();
        assert_eq!(values["area"], 384.0);
        assert!((values["integratedDensity"].as_f64().unwrap() / 384.0 - mean).abs() < 0.0001, "{mode}: {values}");

        // Explicit conversion writes whole 8-bit samples. Measurement retains their fractional
        // values, so the means can differ by up to half a level.
        s.execute("image.mode.grayscale", json!({})).unwrap();
        let gray = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let converted_mean = gray["rows"][0]["values"]["grayMean"].as_f64().unwrap();
        assert!((mean - converted_mean).abs() < 0.51, "{mode}: {mean} vs {converted_mean}");
    }
}

#[test]
fn auto_record_measurements_requires_an_active_source() {
    let mut s = session(160, 120, 8);
    s.execute("image.analysis.selectDataPoints", json!({"reset": true})).unwrap();
    // No selection, ruler or count markers: auto mode refuses and leaves the log empty.
    assert!(s.execute("image.analysis.recordMeasurements", json!({"source": "auto"})).is_err());
    let list = s.execute("measurementLog.list", json!({})).unwrap();
    assert_eq!(list["rows"].as_array().map(Vec::len), Some(0));

    // After Select All, auto mode records the 19,200 px² selection row.
    s.execute("select.all", json!({})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "auto"})).unwrap();
    let list = s.execute("measurementLog.list", json!({})).unwrap();
    let rows = list["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["values"]["area"].as_f64(), Some(19200.0));
}

#[test]
fn active_faint_selection_records_count_zero_with_blank_geometry() {
    use photocraft_color::PixelFormat;
    use photocraft_raster::Surface;

    for level in [64u8, 126u8] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
        s.edit("selection", |doc, _| {
            let mut sel = Surface::new(PixelFormat::GRAY8);
            sel.fill_rect(Rect::new(0, 0, 4, 4), &[f32::from(level) / 255.0]);
            doc.selection = Some(sel);
            Ok(())
        })
        .unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let list = s.execute("measurementLog.list", json!({})).unwrap();
        assert_eq!(list["rows"].as_array().map(Vec::len), Some(1), "level {level}");
        let values = &list["rows"][0]["values"];
        assert_eq!(values["count"].as_u64(), Some(0), "level {level}");
        assert!(values.get("area").is_none(), "level {level}: area should be blank");
        assert!(values.get("width").is_none(), "level {level}: width should be blank");
        assert!(values.get("height").is_none(), "level {level}: height should be blank");
    }
}

/// #16522: each selected patch contributes its rounded level's low byte to both histograms.
#[test]
fn grayscale_hdr_histograms_keep_distinct_highlights_in_features_and_summary() {
    let samples = [0.5_f32, 1.0, 1.25, 2.0, 4.0, 10.0];
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 4, "mode": "grayscale", "depth": 32, "background": "white"})).unwrap();
    s.edit("patches", |doc, _| {
        let surface = doc.background_mut().unwrap().surface_mut().unwrap();
        let mut selection = photocraft_raster::Surface::new(PixelFormat::GRAY8);
        for (i, sample) in samples.into_iter().enumerate() {
            let x = i as i32 * 8;
            let patch = Rect::new(x, 0, x + 4, 4);
            surface.fill_rect(patch, &[sample, 1.0]);
            selection.fill_rect(patch, &[1.0]);
        }
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
    let result = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), samples.len() + 1);
    let mut summary = vec![0_u64; 256];
    for (row, sample) in rows[1..].iter().zip(samples) {
        let bin = (sample * 255.0).round() as usize & 0xff;
        assert_eq!(row["values"]["histogram"][0][bin], 16, "sample {sample}, bin {bin}");
        summary[bin] += 16;
    }
    assert_eq!(rows[0]["values"]["histogram"], json!([summary]));
}

/// #16517: a Grayscale/32 selection reports the median of its actual samples, which sit outside
/// 0..1 and between the steps of a 16-bit grid; the median used to be clamped to 1.0 first.
#[test]
fn measurement_log_median_of_float_samples_stays_between_min_and_max() {
    for (name, first, rest, want_median) in
        [("half", 0.5, 0.5, 0.5), ("two", 2.0, 2.0, 2.0), ("mix", 0.5, 2.0, 2.0), ("small", 0.123_456_79, 0.123_456_79, 0.1235)]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "grayscale", "depth": 32, "background": "white"})).unwrap();
        s.edit("fill", |doc, _| {
            let surface = doc.background_mut().unwrap().surface_mut().unwrap();
            let fmt = surface.format();
            surface.fill_rect(Rect::new(0, 0, 4, 4), &photocraft_raster::from_rgba(&fmt, [rest, rest, rest, 1.0]));
            surface.fill_rect(Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [first, first, first, 1.0]));
            Ok(())
        })
        .unwrap();
        s.execute("select.all", json!({})).unwrap();
        let r = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let v = &r["rows"][0]["values"];
        let (min, max, median) = (v["grayMin"].as_f64().unwrap(), v["grayMax"].as_f64().unwrap(), v["grayMedian"].as_f64().unwrap());
        assert!(min <= median && median <= max, "{name}: median {median} outside {min}..{max}");
        assert!((median - want_median).abs() < 1e-3, "{name}: median {median}, want {want_median}");
    }
}

#[test]
fn measurement_of_rgb16_matches_conversion_to_working_gray() {
    let mut s = session(48, 32, 16);
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    set_primary_stripes(&mut s, 1.0);
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 24, "height": 16})).unwrap();
    let measured = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let converted = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let measured = &measured["rows"][0]["values"];
    let converted = &converted["rows"][0]["values"];
    for field in ["grayMin", "grayMax", "grayMean"] {
        let actual = measured[field].as_f64().unwrap();
        let expected = converted[field].as_f64().unwrap();
        assert!((actual - expected).abs() < 1.0, "{field}: {actual} vs {expected}");
    }
    assert!((measured["integratedDensity"].as_f64().unwrap() / 384.0 - measured["grayMean"].as_f64().unwrap()).abs() < 0.0001);
}

#[test]
fn disjoint_selection_feature_rows_leave_count_empty() {
    let mut s = session(160, 120, 8);
    s.execute("image.analysis.selectDataPoints", json!({"reset": true})).unwrap();
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 24, "height": 16, "mode": "replace"})).unwrap();
    s.execute("select.rect", json!({"x": 72, "y": 16, "width": 12, "height": 8, "mode": "add"})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let list = s.execute("measurementLog.list", json!({})).unwrap();
    let rows = list["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["values"]["count"].as_u64(), Some(2));
    assert_eq!(rows[0]["values"]["area"].as_f64(), Some(480.0));
    assert!(rows[1]["values"].get("count").is_none(), "Feature 1 Count should be empty: {}", rows[1]);
    assert_eq!(rows[1]["values"]["area"].as_f64(), Some(384.0));
    assert!(rows[2]["values"].get("count").is_none(), "Feature 2 Count should be empty: {}", rows[2]);
    assert_eq!(rows[2]["values"]["area"].as_f64(), Some(96.0));
}

#[test]
fn grayscale_16_measurements_match_photoshop_32768_levels() {
    let measure = |cols: [u16; 4]| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "grayscale", "depth": 16, "background": "white"})).unwrap();
        s.edit("paint", |doc, _| {
            let surf = doc.layers[0].surface_mut().unwrap();
            for (x, raw) in cols.into_iter().enumerate() {
                surf.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 4), &[f32::from(raw) / 65535.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        s.execute("measurementLog.list", json!({})).unwrap()["rows"][0]["values"].clone()
    };

    // Uniform 32768/65535 -> 16384 across min/max/mean/median, density 262144, bin 128: 16.
    let half = measure([32768, 32768, 32768, 32768]);
    assert_eq!(half["grayMin"].as_f64(), Some(16384.0));
    assert_eq!(half["grayMax"].as_f64(), Some(16384.0));
    assert_eq!(half["grayMean"].as_f64(), Some(16384.0));
    assert_eq!(half["grayMedian"].as_f64(), Some(16384.0));
    assert_eq!(half["integratedDensity"].as_f64(), Some(262144.0));
    assert_eq!(half["histogram"][0][128].as_u64(), Some(16));

    // Mixed [16384, 49151, 49151, 49151] -> min 8192, max/median 24576, mean 20480, density 327680.
    let mix = measure([16384, 49151, 49151, 49151]);
    assert_eq!(mix["grayMin"].as_f64(), Some(8192.0));
    assert_eq!(mix["grayMax"].as_f64(), Some(24576.0));
    assert_eq!(mix["grayMean"].as_f64(), Some(20480.0));
    assert_eq!(mix["grayMedian"].as_f64(), Some(24576.0));
    assert_eq!(mix["integratedDensity"].as_f64(), Some(327680.0));
    assert_eq!(mix["histogram"][0][64].as_u64(), Some(4));
    assert_eq!(mix["histogram"][0][191].as_u64(), Some(12));

    // Boundary 385/65535 keeps unquantised histogram bin 1 while reporting 193 in 0..=32768.
    let edge = measure([385, 385, 385, 385]);
    assert_eq!(edge["grayMean"].as_f64(), Some(193.0));
    assert_eq!(edge["histogram"][0][1].as_u64(), Some(16));
}

#[test]
fn gray_image_converts_channel_levels_only_for_the_histogram() {
    let s = half_transparent_red();
    let doc = d(&s);
    let r = doc.bounds();
    let n = (r.width() * r.height()) as usize;
    assert!(gray_image(&doc, r, n, s.color(), false).unwrap().1.is_none(), "no histogram wanted, no channel conversion");
    assert_eq!(gray_image(&doc, r, n, s.color(), true).unwrap().1.map(|p| p.len()), Some(3));
}
