//! #30397: a 32-bit document records no median, neither in the summary nor in the rows of the pieces.

use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn a_32_bit_document_leaves_the_median_empty() {
    for (mode, depth, has_median) in [("rgb", 32, false), ("grayscale", 32, false), ("rgb", 16, true), ("rgb", 8, true)] {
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
        let reply = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
        let rows = reply["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "the summary and two pieces");
        for row in rows {
            let values = &row["values"];
            assert_eq!(values.get("grayMedian").is_some(), has_median, "{mode}, {depth} bits: {values}");
            for field in ["grayMin", "grayMax", "grayMean", "integratedDensity"] {
                assert!(values[field].as_f64().is_some_and(|v| v > 0.0), "{mode}, {depth} bits: {field}");
            }
        }
    }
}
