//! #30521: Layer Mask › Apply cuts the layer by a disabled mask as by an enabled one.

use photocraft_geom::Rect;
use serde_json::json;

/// A 40 x 40 blue square at 60,10 with a mask that is white for x < 80, in the given state.
fn masked(enabled: bool, density: f32, feather: f32) -> crate::Session {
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
    s.edit("mask", |doc, active| {
        let mask = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
        (mask.enabled, mask.density, mask.feather) = (enabled, density, feather);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn applying_a_disabled_mask_cuts_like_the_enabled_one_and_undo_brings_it_back_disabled() {
    for (density, feather) in [(1.0, 0.0), (0.5, 0.0), (1.0, 5.0), (0.5, 5.0)] {
        let [cut, same] = [true, false].map(|enabled| {
            let mut s = masked(enabled, density, feather);
            let d = s.active().unwrap();
            let (before, steps) = (d.doc.clone(), d.history.past_len());
            s.execute("layer.layerMask.apply", json!({})).unwrap();
            let d = s.active().unwrap();
            let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
            assert!(layer.mask.is_none());
            let pixels = layer.surface().unwrap().clone();
            assert_eq!(d.history.past_len(), steps + 1);
            s.undo();
            assert_eq!(s.active().unwrap().doc, before);
            pixels
        });
        let at = format!("density {density}, feather {feather}");
        // Measured: the black part of the mask keeps nothing, or what Density leaves of it.
        if feather == 0.0 {
            assert_eq!(cut.rgba(70, 20), [0.0, 0.0, 1.0, 1.0], "{at}");
            assert!((cut.rgba(85, 20)[3] - (1.0 - density)).abs() < 0.01, "{at}");
            let width = if density == 1.0 { 20 } else { 40 };
            assert_eq!(cut.covered_bounds(), Rect::from_xywh(60, 10, width, 40), "{at}");
        } else {
            assert!(cut.rgba(85, 20)[3] < 1.0, "{at}");
        }
        assert_eq!(same.covered_bounds(), cut.covered_bounds(), "{at}");
        assert!(same == cut, "{at}: the disabled mask gives other pixels");
    }
}
