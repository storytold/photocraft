//! Place Scale Marker's names and active layer (#25872): one History step "Place Measurement Scale Marker", the bar
//! layer "Marker Graphic" inside the group, and the group as the active layer with and without the text.

use super::*;

const PLACE: &str = "image.analysis.placeScaleMarker";

fn placed(display_text: bool) -> (Session, Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let r = s.execute(PLACE, json!({"length": 5, "displayText": display_text, "fontSize": 4})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1, "one History step");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Place Measurement Scale Marker"));
    (s, r)
}

#[test]
fn the_bar_layer_is_named_marker_graphic() {
    for text in [true, false] {
        let (s, _) = placed(text);
        let d = s.active().unwrap().doc.clone();
        let group = d.layer(scale_marker_groups(&d)[0]).unwrap();
        assert!(group.children().unwrap().iter().any(|l| l.name == "Marker Graphic"), "text {text}");
    }
}

#[test]
fn the_group_is_the_active_layer_with_and_without_text() {
    for text in [true, false] {
        let (s, r) = placed(text);
        let st = s.active().unwrap();
        assert_eq!(st.active_layer.map(|id| id.0), r["group"].as_u64(), "text {text}");
        assert_eq!(st.active_layer, Some(scale_marker_groups(&st.doc)[0]), "text {text}");
    }
}
