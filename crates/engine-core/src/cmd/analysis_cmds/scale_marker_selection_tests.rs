//! #25873: placing a scale marker drops the selection in the same History step, and the bar does not depend on it.

use super::*;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn fixture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    s
}

fn marker() -> Value {
    json!({"length": 5, "displayText": true, "fontSize": 4})
}

fn has_selection(s: &Session) -> bool {
    s.active().unwrap().doc.selection.is_some()
}

#[test]
fn placing_a_marker_deselects_and_one_undo_brings_the_selection_back() {
    let mut s = fixture();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    assert!(has_selection(&s));
    let before = s.active().unwrap().history.past_len();

    s.execute(PLACE, marker()).unwrap();
    assert!(!has_selection(&s), "no selection after placing");
    assert_eq!(s.active().unwrap().history.past_len(), before + 1, "one History step");

    assert!(s.undo());
    assert!(has_selection(&s), "one Undo restores the selection");
}

#[test]
fn the_bar_is_where_it_is_without_a_selection() {
    let mut plain = fixture();
    let expected = plain.execute(PLACE, marker()).unwrap()["barRect"].clone();

    let mut s = fixture();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
    assert_eq!(s.execute(PLACE, marker()).unwrap()["barRect"], expected);
}
