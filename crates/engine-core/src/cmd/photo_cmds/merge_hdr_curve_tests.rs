//! Merge to HDR Pro takes a toning `curve` for its Local Adaptation method (#14018): a raised
//! midpoint brightens the midtones, and malformed points are refused before anything is merged.

use super::*;

/// A session holding three exposures of one scene (a horizontal ramp), `dt` times as bright each.
fn session_with_exposures() -> Session {
    let (w, h) = (48usize, 32usize);
    let mut s = crate::session();
    for (k, dt) in [0.25f32, 1.0, 4.0].into_iter().enumerate() {
        let mut d = Document::new(format!("e{k}"), Size::new(w as u32, h as u32), ColorMode::Rgb, SampleType::U8);
        let fmt = d.pixel_format();
        let n = fmt.channels();
        let mut data = vec![0.0f32; w * h * n];
        for (i, o) in data.chunks_exact_mut(n).enumerate() {
            let radiance = 0.004 * 2f32.powf((i % w) as f32 / w as f32 * 8.0);
            let v = (radiance * dt).min(1.0);
            let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            photocraft_raster::from_rgba_into(&fmt, [v, v, v, 1.0], o);
        }
        let mut surf = Surface::new(fmt);
        surf.write_region(Rect::new(0, 0, w as i32, h as i32), &data);
        d.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
        s.add_document(d, None);
    }
    s
}

/// The mean of the green channel of the active document (the merged result just made), 0..1.
fn mean_of_active(s: &Session) -> f64 {
    let d = &s.active().unwrap().doc;
    let l = d.layers[0].surface().unwrap();
    let (w, h) = (d.size.width as i32, d.size.height as i32);
    let sum: f64 = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| f64::from(l.rgba(x, y)[1])).sum();
    sum / f64::from(w * h)
}

/// Merges, returns the mean of the result and closes it, so the next merge sees only the sources.
fn merged_mean(s: &mut Session, extra: Value) -> f64 {
    let r = merge(s, extra).unwrap();
    let mean = mean_of_active(s);
    s.close(r["document"].as_u64().unwrap() as usize);
    mean
}

fn merge(s: &mut Session, extra: Value) -> Result<Value> {
    let mut p = json!({"useOpenDocuments": true, "exposures": [0, 2, 4], "mode": "8", "method": "localAdaptation"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("file.automate.mergeToHdrPro", p)
}

#[test]
fn a_raised_midpoint_makes_the_midtones_brighter_than_the_straight_line() {
    let mut s = session_with_exposures();
    let straight = merged_mean(&mut s, json!({}));
    assert!(merged_mean(&mut s, json!({"curve": [[0, 0], [50, 85], [100, 100]]})) > straight, "the raised curve is brighter");
    assert!(merged_mean(&mut s, json!({"curve": [[0, 0], [50, 15], [100, 100]]})) < straight, "the lowered curve is darker");
}

#[test]
fn an_empty_or_null_curve_is_the_straight_line() {
    let mut s = session_with_exposures();
    let none = merged_mean(&mut s, json!({}));
    assert_eq!(none, merged_mean(&mut s, json!({"curve": []})));
    assert_eq!(none, merged_mean(&mut s, json!({"curve": null})));
}

#[test]
fn hdr_curve_points_are_smooth_unless_marked_corner() {
    let mut s = session_with_exposures();
    let smooth = merged_mean(&mut s, json!({"curve": [[0, 0], [25, 25], [50, 78], [100, 100]]}));
    let explicit_smooth = merged_mean(&mut s, json!({"curve": [[0, 0, false], [25, 25, false], [50, 78, false], [100, 100, false]]}));
    let corners = merged_mean(&mut s, json!({"curve": [[0, 0, true], [25, 25, true], [50, 78, true], [100, 100, true]]}));
    assert_eq!(smooth, explicit_smooth);
    assert_ne!(smooth, corners);
}

#[test]
fn malformed_points_are_an_error_and_merge_nothing() {
    let mut s = session_with_exposures();
    let before = s.documents().len();
    let too_many: Vec<Value> = (0..17).map(|i| json!([i * 5, i * 5])).collect();
    let bad = [
        json!("0,0 100,100"),
        json!({"in": 0}),
        json!([[0, 0], [50]]),
        json!([[0, 0], [50, 60, 70]]),
        json!([[0, 0], [50, 60, null]]),
        json!([[0, 0], [50, 60, "true"]]),
        json!([[0, 0], [50, 60, true, false]]),
        json!([[0, 0], ["50", 60]]),
        json!([[0, 0], [101, 100]]),
        json!([[-1, 0], [100, 100]]),
        json!([[0, 0], [100, 120]]),
        json!([[0, 0], [60, 50], [40, 70]]),
        json!([[0, 0], [50, 50], [50, 60]]),
        json!([[0, 0], [70, 20], [70, 80], [100, 100]]),
        Value::Array(too_many),
    ];
    for curve in bad {
        let err = merge(&mut s, json!({"curve": curve.clone()})).expect_err(&format!("{curve} is refused"));
        assert!(err.to_string().contains("curve"), "{err}");
    }
    assert_eq!(s.documents().len(), before, "a refused curve merges nothing");
}

#[test]
fn the_curve_is_checked_even_when_the_method_ignores_it() {
    let mut s = session_with_exposures();
    assert!(merge(&mut s, json!({"method": "highlightCompression", "curve": [[0, 0], [10, 200]]})).is_err());
    assert!(merge(&mut s, json!({"mode": "32", "curve": "bad"})).is_err());
}

#[test]
fn inputs_that_increase_by_less_than_an_f32_step_are_still_increasing() {
    let curve = json!({"curve": [[0, 0], [60, 20], [60.000001, 30], [100, 100]]});
    assert!(super::hdr_curve_param(&curve, "file.automate.mergeToHdrPro").is_ok());
}
