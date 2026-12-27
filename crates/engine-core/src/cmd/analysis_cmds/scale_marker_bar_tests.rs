//! The Place Scale Marker bar's size and position, measured against the reference application
//! (#16547): on a 160 x 120 px document at 20 px = 5 mm with a 4 pt caption, the bar is 20 x 4 px,
//! 8 px from the left edge, and sits at the same place whether the caption is above or hidden.

use super::*;

fn marker(extra: Value) -> Vec<i64> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 120, "resolution": 72, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let mut p = json!({"length": 5, "font": "Times New Roman", "fontSize": 4, "color": "black"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let r = s.execute("image.analysis.placeScaleMarker", p).unwrap();
    r["barRect"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect()
}

#[test]
fn bar_matches_the_measured_size_and_position() {
    assert_eq!(marker(json!({"textPosition": "bottom"})), [8, 101, 28, 105]);
    assert_eq!(marker(json!({"textPosition": "top"})), [8, 110, 28, 114]);
    assert_eq!(marker(json!({"displayText": false})), [8, 110, 28, 114]);
}

#[test]
fn a_larger_caption_does_not_thicken_the_bar() {
    // The bar's height follows the resolution, not the caption's size (#25871).
    let thin = marker(json!({"fontSize": 4, "displayText": false}));
    let large = marker(json!({"fontSize": 40, "displayText": false}));
    assert_eq!(large[3] - large[1], thin[3] - thin[1]);
}

#[test]
fn bar_never_exceeds_a_quarter_of_a_short_image() {
    // Below 16 px of height the quarter-height cap and the 4 px floor cannot both hold; the cap wins.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 160, "height": 12, "resolution": 72, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 5, "fontSize": 4, "displayText": false, "color": "black"})).unwrap();
    let rect: Vec<i64> = r["barRect"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    assert!(rect[3] - rect[1] <= 3, "a quarter of 12 px, not the 4 px floor: {rect:?}");
    assert!(rect[3] > rect[1], "the bar still has a height");
}

#[test]
fn a_caption_under_a_clamped_bar_stays_on_the_canvas() {
    // 100 x 40 px at 300 ppi with a 12 pt caption (50 px): the room under the bar does not fit, the bar goes to
    // the top, and the caption's baseline stays inside the image. (A 100 px tall image fits the bar since #25871.)
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 40, "resolution": 300, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 5, "fontSize": 12, "color": "black"})).unwrap();
    let rect: Vec<i64> = r["barRect"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    assert_eq!(rect[1], 0, "the bar is pulled up to the top: {rect:?}");
    let id = r["text"].as_u64().unwrap_or_else(|| panic!("a text layer: {r}"));
    let d = &s.active().unwrap().doc;
    let (_, _, layer) = d.walk().into_iter().find(|(_, _, l)| l.id.0 == id).unwrap();
    let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("the caption is text") };
    let baseline = t.transform.m[5];
    assert!(baseline > rect[3] as f64, "the caption is under the bar: {baseline}");
    assert!(baseline <= 40.0, "the caption's baseline is on the 40 px canvas: {baseline}");
}
