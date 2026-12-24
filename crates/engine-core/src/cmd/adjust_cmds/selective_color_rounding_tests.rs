//! #26549: Selective Color's percentages are whole numbers, as in the reference application: a
//! value is clamped to -100..100 and rounded (half away from zero, which the reference wasn't
//! measured on), in the per-range arrays and the dialog's single-range form alike.

use super::selective_from_params;
use crate::Session;
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use serde_json::{Value, json};

fn rows(p: Value) -> [[f32; 4]; 9] {
    match selective_from_params(&p, None).unwrap() {
        Adjustment::SelectiveColor { adjustments, .. } => adjustments,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_fractional_percentage_is_rounded_half_away_from_zero() {
    for (given, want) in [(12.7, 13.0), (12.5, 13.0), (-12.5, -13.0), (12.4, 12.0), (-0.4, 0.0), (99.6, 100.0), (150.0, 100.0), (-150.0, -100.0)] {
        assert_eq!(rows(json!({"reds": [given, 0, 0, 0]}))[0], [want, 0.0, 0.0, 0.0], "reds [{given}, …]");
        assert_eq!(rows(json!({"colors": "blues", "cyan": given}))[4], [want, 0.0, 0.0, 0.0], "single-range cyan {given}");
    }
    // Anything but a number is still an error.
    assert!(selective_from_params(&json!({"reds": ["12.7", 0, 0, 0]}), None).is_err());
    assert!(selective_from_params(&json!({"colors": "reds", "cyan": true}), None).is_err());
}

fn red_document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 8, "mode": "rgb", "background": "white"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.write_region(b, &red.repeat((b.width() * b.height()) as usize));
        Ok(())
    })
    .unwrap();
    s
}

fn pixel(s: &Session) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(3, 3)
}

#[test]
fn a_fractional_value_gives_the_rounded_values_pixels() {
    let adjusted = |reds: Value| {
        let mut s = red_document();
        s.execute("image.adjustments.selectiveColor", json!({"method": "absolute", "reds": reds})).unwrap();
        pixel(&s)
    };
    assert_eq!(adjusted(json!([12.7, 0, 0, 0])), adjusted(json!([13, 0, 0, 0])));
}

#[test]
fn an_adjustment_layer_stores_the_rounded_values() {
    let mut s = red_document();
    let r = s.execute("layer.newAdjustmentLayer.selectiveColor", json!({"reds": [12.7, -12.5, 0.4, 150]})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let stored = |s: &Session| match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Adjustment(Adjustment::SelectiveColor { adjustments, .. }) => *adjustments,
        other => panic!("{other:?}"),
    };
    assert_eq!(stored(&s)[0], [13.0, -13.0, 0.0, 100.0]);
    s.execute("layer.setAdjustment", json!({"layer": id.0, "colors": "reds", "yellow": 33.5})).unwrap();
    assert_eq!(stored(&s)[0], [13.0, -13.0, 34.0, 100.0]);
}
