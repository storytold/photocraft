//! #16543: Record Measurements for the Count source with no stored marker refuses and logs nothing, rather than
//! recording a Count 0 row. A stored marker in a hidden group still counts as data.

use super::*;

const RECORD: &str = "image.analysis.recordMeasurements";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    s
}

fn log_len(s: &mut Session) -> usize {
    s.execute("measurementLog.list", json!({})).unwrap()["rows"].as_array().map_or(0, Vec::len)
}

#[test]
fn the_count_source_without_markers_refuses_and_logs_nothing() {
    let mut s = session();
    let e = s.execute(RECORD, json!({"source": "count"})).unwrap_err();
    assert_eq!(e.to_string(), NO_COUNT_MARKERS);
    assert_eq!(log_len(&mut s), 0);

    // The refused attempt used up no label number.
    s.execute("count.add", json!({"x": 39, "y": 35})).unwrap();
    let r = s.execute(RECORD, json!({"source": "count"})).unwrap();
    assert_eq!(r["rows"][0]["values"]["label"], json!("Count 1"), "{r}");
    assert_eq!(r["rows"][0]["values"]["count"], json!(1), "{r}");
}

#[test]
fn a_marker_in_a_hidden_group_is_still_a_stored_marker() {
    let mut s = session();
    s.execute("count.add", json!({"x": 10, "y": 10})).unwrap();
    s.execute("count.setGroup", json!({"group": 0, "visible": false})).unwrap();
    assert!(s.execute(RECORD, json!({"source": "count"})).is_ok());
}
