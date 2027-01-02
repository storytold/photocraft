//! #30393: the per-piece rows of a disjoint selection are labelled "<summary label> - Feature N", like the
//! Protractor rows, so they read as parts of the measurement above them.

use super::*;

const RECORD: &str = "image.analysis.recordMeasurements";

fn two_piece_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 24, "height": 16, "mode": "replace"})).unwrap();
    s.execute("select.rect", json!({"x": 72, "y": 16, "width": 12, "height": 8, "mode": "add"})).unwrap();
    s
}

fn labels(s: &mut Session) -> Vec<String> {
    let list = s.execute("measurementLog.list", json!({})).unwrap();
    list["rows"].as_array().unwrap().iter().map(|r| r["values"]["label"].as_str().unwrap_or_default().to_string()).collect()
}

#[test]
fn piece_rows_carry_the_measurement_label() {
    let mut s = two_piece_session();
    s.execute(RECORD, json!({"source": "selection"})).unwrap();
    assert_eq!(labels(&mut s), ["Measurement 1", "Measurement 1 - Feature 1", "Measurement 1 - Feature 2"]);
}

#[test]
fn the_second_recording_uses_the_next_number_and_a_single_piece_has_no_piece_rows() {
    let mut s = two_piece_session();
    s.execute(RECORD, json!({"source": "selection"})).unwrap();
    s.execute(RECORD, json!({"source": "selection"})).unwrap();
    let l = labels(&mut s);
    assert_eq!(l[3..], ["Measurement 2", "Measurement 2 - Feature 1", "Measurement 2 - Feature 2"]);
    // One piece: only the summary row, as before.
    s.execute("select.rect", json!({"x": 16, "y": 16, "width": 24, "height": 16, "mode": "replace"})).unwrap();
    s.execute(RECORD, json!({"source": "selection"})).unwrap();
    assert_eq!(labels(&mut s).len(), 7);
    assert_eq!(labels(&mut s)[6], "Measurement 3");
}
