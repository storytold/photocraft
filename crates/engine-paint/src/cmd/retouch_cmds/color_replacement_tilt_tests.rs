//! Color Replacement with the size on Pen Tilt: the live preview and the commit paint one dab (#16714).

use super::*;

/// Colour Replacement's commit reads the pen's tilt from its points (unlike the other retouch
/// tools), so its live preview must size the dabs from the same reading.
#[test]
fn color_replacement_preview_keeps_the_reported_tilt() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": 8, "mode": "rgb", "background": "#dc1e1e"})).unwrap();
    s.execute("tools.setBrush", json!({"size": 30, "hardness": 1.0, "shapeDynamics": {"enabled": true, "size": {"control": "penTilt"}, "tiltScale": 2.0}}))
        .unwrap();
    // A leaning pen, which Tilt Scale stretches: the preview without the tilt would be shorter.
    let p = json!({"points": [[32, 32, 1.0, 60, 0, 0, 0, 1]], "color": [0.0, 0.0, 1.0, 1.0]});
    let replaced = |surf: &photocraft_raster::Surface| (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).filter(|&(x, y)| surf.rgba(x, y)[2] > 0.5).count();
    let live = crate::brush_cmds::live_color_replacement(&s, &p).unwrap();
    let previewed = replaced(live.doc.layers[0].surface().unwrap());
    s.execute("paint.colorReplacement", p).unwrap();
    let committed = replaced(s.active().unwrap().doc.layers[0].surface().unwrap());
    assert!(committed > 0, "the commit replaced something");
    assert_eq!(previewed, committed, "the preview shows the dab the commit paints");
}
