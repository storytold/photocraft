//! #25567: a Black & White adjustment layer keeps weights outside the panel's -200..300, from a
//! script or a PSD file, and its pixels use them; Image > Adjustments > Black & White still holds
//! them to that range.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::Session;

/// A 2x2 RGB document filled with `rgb` (0..255).
fn session(rgb: [u8; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
    let c = rgb.map(|v| f32::from(v) / 255.0);
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<_> = (0..b.width() * b.height()).flat_map(|_| photocraft_raster::from_rgba(&fmt, [c[0], c[1], c[2], 1.0])).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// The grey of the flattened document, 0..255.
fn gray(s: &Session) -> f32 {
    let px = photocraft_compose::flatten(&s.active().unwrap().doc).into_px()[0];
    px[0] * 255.0
}

/// The weights of the active layer's Black & White adjustment.
fn weights(s: &Session) -> [f32; 6] {
    let d = s.active().unwrap();
    match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
        LayerContent::Adjustment(Adjustment::BlackWhite { weights, .. }) => *weights,
        other => panic!("not a Black & White layer: {}", other.kind_name()),
    }
}

#[test]
fn a_layer_keeps_out_of_range_weights_and_the_pixels_use_them() {
    let mut s = session([60, 50, 50]);
    s.execute("layer.newAdjustmentLayer.blackWhite", json!({"reds": 300})).unwrap();
    let at_end = gray(&s);
    s.execute("history.undo", json!({})).unwrap();
    s.execute("layer.newAdjustmentLayer.blackWhite", json!({"reds": 999})).unwrap();
    assert_eq!(weights(&s)[0], 999.0);
    assert!(gray(&s) > at_end + 50.0, "Reds 999 is brighter than Reds 300: {} vs {at_end}", gray(&s));
    // The grey #25567 measured in the reference application.
    assert!((gray(&s) - 150.0).abs() < 0.5, "Reds 999 on (60,50,50) is 150: {}", gray(&s));

    let mut s = session([250, 245, 245]);
    s.execute("layer.newAdjustmentLayer.blackWhite", json!({})).unwrap();
    s.execute("layer.setAdjustment", json!({"reds": -200})).unwrap();
    let at_end = gray(&s);
    s.execute("layer.setAdjustment", json!({"reds": -500})).unwrap();
    assert_eq!(weights(&s)[0], -500.0);
    assert!(gray(&s) < at_end - 10.0, "Reds -500 is darker than Reds -200: {} vs {at_end}", gray(&s));
    assert!((gray(&s) - 220.0).abs() < 0.5, "Reds -500 on (250,245,245) is 220: {}", gray(&s));
}

#[test]
fn a_psd_round_trip_keeps_the_weights() {
    let mut s = session([60, 50, 50]);
    s.execute("layer.newAdjustmentLayer.blackWhite", json!({"reds": 999, "blues": -500})).unwrap();
    let doc = &s.active().unwrap().doc;
    let out = photocraft_io::export(doc, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
    let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
    let kept = back.walk().into_iter().find_map(|(_, _, l)| match &l.content {
        LayerContent::Adjustment(Adjustment::BlackWhite { weights, .. }) => Some(*weights),
        _ => None,
    });
    let kept = kept.expect("the Black & White layer comes back");
    assert_eq!((kept[0], kept[4]), (999.0, -500.0));
}

#[test]
fn a_non_number_is_still_refused() {
    let mut s = session([60, 50, 50]);
    assert!(s.execute("layer.newAdjustmentLayer.blackWhite", json!({"reds": "lots"})).is_err());
}

#[test]
fn image_adjustments_keeps_its_range() {
    // The destructive command keeps today's -200..300 range: a value beyond it is refused and
    // the pixels stay as they were.
    let mut s = session([60, 50, 50]);
    let before = gray(&s);
    assert!(s.execute("image.adjustments.blackWhite", json!({"reds": 999})).is_err());
    assert!((gray(&s) - before).abs() < 0.5);
}
