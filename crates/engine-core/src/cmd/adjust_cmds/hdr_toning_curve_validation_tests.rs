//! Command validation before HDR Toning flattens the document.

use super::*;

const CMD: &str = "image.adjustments.hdrToning";

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

#[test]
fn malformed_local_adaptation_curves_leave_the_document_and_history_intact() {
    for curve in [
        Value::Null,
        json!({"0": [0, 0]}),
        json!([{"0": 0, "1": 0}]),
        json!([[0]]),
        json!([[0, 0, true]]),
        json!([[0, "0"]]),
        json!([[0, 0], [-0.5, 1]]),
        json!([[0, 255.5]]),
        json!(vec![[0, 0]; 257]),
    ] {
        for explicit in [false, true] {
            let mut s = document();
            let d = s.active().unwrap();
            let before = d.doc.clone();
            let history = d.history.past_len();
            let mut params = json!({"curve": curve});
            if explicit {
                params["method"] = json!("localAdaptation");
            }
            let result = s.execute(CMD, params.clone());
            assert!(result.is_err(), "accepted {params}");
            let error = result.unwrap_err();
            assert!(matches!(&error, crate::EngineError::BadParams { msg, .. } if msg.contains("curve")), "{params}: {error}");
            let after = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before, &after.doc), "{params}");
            assert_eq!(after.history.past_len(), history, "{params}");
        }
    }
}

#[test]
fn valid_pairs_and_ignored_curves_still_tone_and_flatten() {
    for params in [
        json!({}),
        json!({"curve": []}),
        json!({"curve": [[255, 255], [0, 0], [127.5, 42.25]]}),
        json!({"curve": (0..=255).map(|v| [v, v]).collect::<Vec<_>>()}),
        json!({"method": "exposureGamma", "curve": [[0]]}),
        json!({"method": "highlightCompression", "curve": [[0, 300]]}),
        json!({"method": "equalizeHistogram", "curve": [[-1, true]]}),
    ] {
        let mut s = document();
        let history = s.active().unwrap().history.past_len();
        s.execute(CMD, params.clone()).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.doc.layers.len(), 1, "{params}");
        assert_eq!(d.history.past_len(), history + 1, "{params}");
    }
}

#[test]
fn a_valid_curve_still_changes_midtones() {
    let toned_level = |params| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.edit("Gray patch", |doc, active| {
            let bounds = doc.bounds();
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surface.format();
            let ramp: Vec<f32> = (0..8)
                .flat_map(|x| {
                    let v = x as f32 / 7.0;
                    photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0])
                })
                .collect();
            surface.write_region(bounds, &ramp.repeat(8));
            Ok(())
        })
        .unwrap();
        s.execute(CMD, params).unwrap();
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[0]
    };
    let straight = toned_level(json!({}));
    assert_eq!(straight, toned_level(json!({"curve": [[0, 0], [255, 255]]})));
    let darker = toned_level(json!({"curve": [[255, 192], [128, 64], [0, 0]]}));
    assert!(darker < straight, "curve did not darken the midtone: {darker} >= {straight}");
}
