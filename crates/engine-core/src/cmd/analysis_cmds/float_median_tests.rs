//! #30397: a 32-bit RGB or Grayscale document records no median, neither in the summary nor in the rows of the pieces.

use photocraft_geom::Rect;
use serde_json::json;

use super::{log_columns, log_csv};
use crate::Session;

/// A document whose left half is dark, with a piece of each half selected.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.edit("dark half", |doc, _| {
        let surface = doc.background_mut().unwrap().surface_mut().unwrap();
        let dark = photocraft_raster::from_rgba(&surface.format(), [0.2, 0.2, 0.2, 1.0]);
        surface.fill_rect(Rect::new(0, 0, 10, 10), &dark);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.rect", json!({"x": 12, "y": 0, "width": 6, "height": 4, "mode": "add"})).unwrap();
    s
}

#[test]
fn a_32_bit_document_leaves_the_median_empty() {
    // CMYK and Lab with 32 bits were not measured and keep their median.
    for (mode, depth, has_median) in [("rgb", 32, false), ("grayscale", 32, false), ("cmyk", 32, true), ("lab", 32, true), ("rgb", 16, true), ("rgb", 8, true)]
    {
        let mut s = session(mode, depth);
        let reply = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let rows = reply["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "the summary and two pieces");
        for row in rows {
            let values = &row["values"];
            let median = values.get("grayMedian").expect("the row holds the field, so the column stays");
            assert!(if has_median { median.is_number() } else { median.is_null() }, "{mode}, {depth} bits: {values}");
            for field in ["grayMin", "grayMax", "grayMean", "integratedDensity"] {
                assert!(values[field].as_f64().is_some_and(|v| v > 0.0), "{mode}, {depth} bits: {field}");
            }
        }
    }
}

/// The panel and the export keep the column, with empty cells, also when the median is all that is recorded.
#[test]
fn the_column_of_an_empty_median_stays() {
    let mut s = session("rgb", 32);
    s.execute("image.analysis.selectDataPoints", json!({"selection": ["grayMedian"]})).unwrap();
    s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    let log = &s.analysis.log;
    let points = &s.analysis.data_points;
    assert!(log.len() == 3 && log_columns(log, points).contains(&"grayMedian"), "{:?}", log_columns(log, points));
    let csv = log_csv(log, points);
    let column = csv.lines().next().unwrap().split(',').position(|name| name == "Gray Value (Median)").unwrap();
    assert!(csv.lines().skip(1).all(|row| matches!(row.split(',').nth(column), Some("" | "\"\""))), "{csv}");
    assert!(csv.lines().count() == 4 && !csv.lines().any(str::is_empty), "a blank line is no row: {csv}");
    let text = super::log_text(log, points, '.').text;
    assert!(text.lines().count() == 4 && !text.lines().any(str::is_empty), "a blank line is no row: {text}");
}
