//! The Gradient Map the Adjustment Brush makes starts with the Smooth method (#31688). The expected
//! levels are measured in the reference application.

use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

/// The patches (fill colour) and the grey level the reference application's new layer turns each into.
const PATCHES: [(&str, i32); 11] = [
    ("#000000", 0),
    ("#242424", 5),
    ("#494949", 39),
    ("#6d6d6d", 78),
    ("#929292", 121),
    ("#b6b6b6", 167),
    ("#dbdbdb", 216),
    ("#ffffff", 255),
    ("#c82828", 55),
    ("#28a03c", 83),
    ("#283cc8", 35),
];

#[test]
fn a_new_gradient_map_layer_draws_the_smooth_ramp() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 10 * PATCHES.len(), "height": 10, "background": "white"})).unwrap();
    for (i, (color, _)) in PATCHES.iter().enumerate() {
        s.execute("select.rect", json!({"x": 10 * i, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    // The selection becomes the mask, so the adjustment covers every patch.
    s.execute("select.all", json!({})).unwrap();
    s.execute("paint.adjustmentBrush", json!({"kind": "gradientMap", "points": [[5, 5]]})).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Adjustment(Adjustment::GradientMap { source: Some(source), .. }) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else {
        panic!("a Gradient Map layer that keeps its gradient's method")
    };
    assert_eq!(source.method, "smooth");

    s.execute("layer.flattenImage", json!({})).unwrap();
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    for (i, (color, want)) in PATCHES.iter().enumerate() {
        for channel in 0..3 {
            let got = (surface.sample_channel(10 * i as i32 + 5, 5, channel) * 255.0).round() as i32;
            // Black and white stay exact, the other levels are the measured ones within a few.
            let tolerance = if matches!(want, 0 | 255) { 0 } else { 3 };
            assert!((got - want).abs() <= tolerance, "{color}, channel {channel}: {got}, not {want}");
        }
    }
}
