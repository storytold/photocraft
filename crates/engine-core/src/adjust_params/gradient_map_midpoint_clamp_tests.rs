//! #25660: Gradient Map script midpoints below 0.05 clamp to the minimum; values above 0.95 and invalid values stay refused.

use photocraft_doc::LayerContent;

use crate::Session;

use super::*;

fn stops() -> Value {
    json!([[0, "#000000"], [1, "#ffffff"]])
}

fn source(midpoints: Value) -> Value {
    json!({"stops": stops(), "midpoints": midpoints})
}

fn source_midpoints(adjustment: &Adjustment) -> &[f32] {
    let Adjustment::GradientMap { source: Some(src), .. } = adjustment else { panic!("{adjustment:?}") };
    &src.midpoints
}

fn layer_midpoints(s: &Session, layer: u64) -> Vec<f32> {
    match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap().content {
        LayerContent::Adjustment(adjustment) => source_midpoints(adjustment).to_vec(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn low_midpoints_clamp_to_the_minimum() {
    for (given, expected) in [(json!(0), 0.05), (json!(-1), 0.05), (json!(0.049), 0.05), (json!(0.05), 0.05), (json!(0.95), 0.95)] {
        let parsed = from_params("gradientMap", &json!({"source": source(json!([given]))}), None, ColorMode::Rgb).unwrap();
        let actual = source_midpoints(&parsed)[0];
        assert!((actual - expected).abs() < 1e-6, "{given}: {actual}");
    }
}

#[test]
fn high_or_non_numeric_midpoints_and_wrong_counts_stay_refused() {
    for midpoints in [json!([0.9501]), json!([1]), json!(["0.5"]), json!([null]), json!([true]), json!([0.5, 0.5]), json!([]), json!(0.5)] {
        let params = json!({"source": source(midpoints.clone())});
        assert!(from_params("gradientMap", &params, None, ColorMode::Rgb).is_err(), "{midpoints}");
    }
}

#[test]
fn layer_commands_store_low_midpoints_as_the_minimum() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1, "height": 1})).unwrap();
    let layer = s.execute("layer.newAdjustmentLayer.gradientMap", json!({"source": source(json!([0]))})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(layer_midpoints(&s, layer), vec![0.05]);
    s.execute("layer.setAdjustment", json!({"layer": layer, "source": source(json!([-0.2]))})).unwrap();
    assert_eq!(layer_midpoints(&s, layer), vec![0.05]);
}
