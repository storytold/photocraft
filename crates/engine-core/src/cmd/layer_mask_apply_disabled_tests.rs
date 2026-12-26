//! #30521: Layer Mask › Apply cuts the layer by a disabled mask as by an enabled one.

use photocraft_geom::Rect;
use serde_json::json;

/// A 40 x 40 square at 60,10 whose mask shows x < 80 only.
fn masked(enabled: bool) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s.edit("square", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::from_xywh(60, 10, 40, 40), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 100})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    if !enabled {
        s.execute("layer.layerMask.enabled", json!({"enabled": false})).unwrap();
    }
    s
}

#[test]
fn applying_a_disabled_mask_cuts_the_layer_and_undo_brings_it_back_disabled() {
    for enabled in [true, false] {
        let mut s = masked(enabled);
        let d = s.active().unwrap();
        let (before, steps) = (d.doc.clone(), d.history.past_len());
        assert_eq!(before.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().enabled, enabled);
        s.execute("layer.layerMask.apply", json!({})).unwrap();
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert!(layer.mask.is_none());
        let pixels = layer.surface().unwrap();
        assert_eq!(pixels.rgba(70, 20), [0.0, 0.0, 1.0, 1.0], "enabled: {enabled}");
        assert_eq!(pixels.rgba(85, 20)[3], 0.0, "enabled: {enabled}");
        assert_eq!(pixels.covered_bounds(), Rect::from_xywh(60, 10, 20, 40), "enabled: {enabled}");
        assert_eq!(d.history.past_len(), steps + 1);
        s.undo();
        assert_eq!(s.active().unwrap().doc, before);
    }
}
