use serde_json::json;

const APPLY: &str = "layer.layerMask.apply";

fn masked() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 12})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 6, "height": 12})).unwrap();
    s.execute("layer.layerMask.hideSelection", json!({})).unwrap();
    s
}

#[test]
fn applying_the_mask_keeps_the_pixel_lock_and_undo_restores_the_mask() {
    let mut s = masked();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let d = s.active().unwrap();
    let (before, steps) = (d.doc.clone(), d.history.past_len());
    s.execute(APPLY, json!({})).unwrap();
    let d = s.active().unwrap();
    let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
    assert!(layer.locks.pixels && layer.mask.is_none());
    let pixels = layer.surface().unwrap();
    assert_eq!(pixels.rgba(2, 4)[3], 0.0);
    assert_eq!(pixels.rgba(9, 4)[3], 1.0);
    assert_eq!(d.history.past_len(), steps + 1);
    assert_eq!(d.history.undo_label(), Some("Apply Layer Mask"));
    s.undo();
    assert_eq!(s.active().unwrap().doc, before);
}

#[test]
fn lock_all_still_prevents_applying_the_mask() {
    let mut s = masked();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let before = s.active().unwrap().doc.clone();
    assert!(s.execute(APPLY, json!({})).is_err());
    assert_eq!(s.active().unwrap().doc, before);
}
