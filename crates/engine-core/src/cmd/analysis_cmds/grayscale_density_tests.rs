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
    assert_eq!(density(&summary(&pieces, 129.0)), expected);
}

#[test]
fn higher_depths_keep_fractional_gray_means() {
    for (depth, level) in [(SampleType::U16, 1.0 / 32768.0), (SampleType::F32, 0.125)] {
        let features = measure_features(&[true, true], &[0.0, level], 2, 1, (0, 0), gray_range(depth));
        assert_eq!(features[0].gray_mean, f64::from(level) * gray_range(depth) / 2.0);
    }
}
