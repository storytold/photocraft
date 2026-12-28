use super::*;

fn density(feature: &Feature) -> f64 {
    let mut row = Map::new();
    feature_values(&mut row, feature, None, 1.0);
    row["integratedDensity"].as_f64().unwrap()
}

#[test]
fn eight_bit_gray_density_sums_whole_levels() {
    let mut samples = vec![129.0 / 255.0; 5000];
    let mask = vec![true; samples.len()];
    let flat = measure_features(&mask, &samples, 100, 50, (0, 0), gray_range(SampleType::U8));
    assert_eq!(flat[0].gray_mean, 129.0);
    assert_eq!(density(&flat[0]), 129.0 * samples.len() as f64);

    samples[..1212].fill(128.0 / 255.0);
    let mixed = measure_features(&mask, &samples, 100, 50, (0, 0), gray_range(SampleType::U8));
    let expected = 1212.0 * 128.0 + 3788.0 * 129.0;
    assert_eq!(density(&mixed[0]), expected);

    samples.insert(1212, 0.0);
    let mut mask = mask;
    mask.insert(1212, false);
    let pieces = measure_features(&mask, &samples, samples.len(), 1, (0, 0), gray_range(SampleType::U8));
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces.iter().map(density).sum::<f64>(), expected);
    assert_eq!(density(&summary(&pieces, Some(129.0))), expected);
}

#[test]
fn higher_depths_keep_fractional_gray_means() {
    for (depth, level) in [(SampleType::U16, 1.0 / 32768.0), (SampleType::F32, 0.125)] {
        let features = measure_features(&[true, true], &[0.0, level], 2, 1, (0, 0), gray_range(depth));
        assert_eq!(features[0].gray_mean, f64::from(level) * gray_range(depth) / 2.0);
    }
}

#[test]
fn fractional_composite_gray_mean_stays_between_min_and_max() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Shade"})).unwrap();
    s.edit("fill", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        crate::pixels_mut(layer)?.fill_rect(Rect::new(0, 0, 8, 4), &[0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    // Black at half opacity over white composites between two 8-bit levels.
    let shade = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.setProps", json!({"layer": shade, "opacity": 0.5})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 4})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 0, "width": 2, "height": 4, "mode": "add"})).unwrap();

    let result = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "summary + 2 features");
    for row in rows {
        let value = |key: &str| row["values"][key].as_f64().unwrap();
        let (min, max) = (value("grayMin"), value("grayMax"));
        for key in ["grayMean", "grayMedian"] {
            assert!(min <= value(key) && value(key) <= max, "{key} outside {min}..{max}: {row}");
        }
    }
}
