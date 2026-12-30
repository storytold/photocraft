//! #24854: a calibrated area is `area × factor²`, which carries binary noise
//! (0.00027200000000000005, 1.8888888888888886) into the Measurement Log panel and its CSV. It is
//! rounded to six significant digits, keeping at least the six decimals of its neighbours (#30795), so a
//! tiny area is not rounded away (#16552) and a large one loses nothing.

use super::*;

const RECORD: &str = "image.analysis.recordMeasurements";

/// The 17 px² selection of `record_selection_preserves_small_calibrated_areas`: 1×1 at (16, 16) and 4×4 at (40, 40).
fn seventeen_px(pixel_length: f64, logical_length: f64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 1, "height": 1})).unwrap();
    s.execute("select.rect", json!({"x": 40, "y": 40, "width": 4, "height": 4, "mode": "add"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"pixelLength": pixel_length, "logicalLength": logical_length, "units": "mm"})).unwrap();
    s
}

/// The summary row's area as the panel shows it (`Value::to_string`), and the CSV's last-but-one line.
fn summary_area(s: &mut Session) -> (String, String) {
    let r = s.execute(RECORD, json!({"source": "selection", "dateTime": "t"})).unwrap();
    let panel = r["rows"][0]["values"]["area"].to_string();
    let csv = s.execute("measurementLog.export", json!({})).unwrap()["csv"].as_str().unwrap().to_string();
    (panel, csv)
}

#[test]
fn a_tiny_calibrated_area_shows_without_float_noise() {
    // 125 px = 0.5 mm: 0.004 mm/px.
    let (panel, csv) = summary_area(&mut seventeen_px(125.0, 0.5));
    assert_eq!(panel, "0.000272");
    assert!(csv.contains(",0.000272,"), "{csv}");
    assert!(!csv.contains("0.00027200000000000005"), "{csv}");
}

#[test]
fn a_repeating_calibrated_area_keeps_six_decimals() {
    // 3 px = 1 mm: 1/3 mm/px, 17/9 mm².
    let (panel, csv) = summary_area(&mut seventeen_px(3.0, 1.0));
    assert_eq!(panel, "1.888889");
    assert!(csv.contains(",1.888889,"), "{csv}");
}

#[test]
fn pixel_areas_are_unchanged() {
    let (panel, _) = summary_area(&mut seventeen_px(1.0, 1.0));
    assert_eq!(panel, "17.0");
}

#[test]
fn rounding_keeps_small_and_large_values() {
    assert_eq!(round_area(0.004 * 0.004), 0.000016);
    assert_eq!(round_area(1.234567891e-9), 1.23457e-9, "six significant digits however small");
    assert_eq!(round_area(19_200.0), 19_200.0);
    assert_eq!(round_area(123_456_789.0), 123_456_789.0, "a large pixel count is never rounded away");
    assert_eq!(round_area(1234.567891234), 1234.567891, "never fewer decimals than the six of its neighbours");
    assert_eq!(round_area(0.0), 0.0);
    assert!(round_area(f64::NAN).is_nan());
    assert_eq!(round_area(f64::INFINITY), f64::INFINITY);
    assert!(round_area(f64::MIN_POSITIVE / 4.0) > 0.0, "a subnormal value is not rounded to zero");
}

/// A length can be too large to round: it stays what it is instead of becoming infinite, which JSON writes as null.
#[test]
fn rounding_keeps_a_huge_value() {
    for huge in [1e303, 810_790_000_000_000.0] {
        assert_eq!(round6(huge), huge);
    }
    assert_eq!(round6(1.23456789), 1.234568);
}
