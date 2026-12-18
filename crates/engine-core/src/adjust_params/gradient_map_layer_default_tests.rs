//! Gradient Map layer defaults capture the current swatches.
use super::*;
use photocraft_doc::LayerContent;

#[test]
fn layer_captures_swatches_and_preserves_explicit_stops() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("tools.setColors", json!({"foreground": "#00ff00", "background": "#ffffff"})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, source, reverse, dither }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content
    else {
        panic!("expected gradient map")
    };
    assert_eq!(stops.first().unwrap().1, [1.0, 0.0, 0.0]);
    assert_eq!(stops.last().unwrap().1, [0.0, 0.0, 1.0]);
    assert!(source.is_some() && !reverse && !dither);
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap()["layer"].as_u64().unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { source, .. }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else {
        panic!("expected gradient map")
    };
    assert!(source.is_none());
}

#[test]
fn layer_smooth_black_white_matches_measured_gray_ramp() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "depth": 8, "mode": "rgb"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    let id = s.execute("layer.newAdjustmentLayer.gradientMap", json!({})).unwrap()["layer"].as_u64().unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { stops, .. }) = &st.doc.layer(photocraft_doc::LayerId(id)).unwrap().content else {
        panic!("expected gradient map")
    };
    let expected = [0, 0, 4, 15, 30, 46, 64, 82, 100, 118, 138, 159, 180, 202, 222, 241, 255];
    for (input, target) in (0..=240).step_by(16).chain(std::iter::once(255)).zip(expected) {
        let t = input as f32 / 255.0;
        let pair = stops.windows(2).find(|p| t <= p[1].0).unwrap();
        let f = (t - pair[0].0) / (pair[1].0 - pair[0].0);
        let actual = ((pair[0].1[0] + f * (pair[1].1[0] - pair[0].1[0])) * 255.0).round() as i32;
        assert!((actual - target).abs() <= 1, "{input}: {actual} vs {target}");
    }
}
