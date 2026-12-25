//! #33229: the Healing Brush at the canvas edge. The empty area outside the canvas is no colour to heal towards.

use super::*;

#[test]
fn a_spot_at_each_canvas_edge_heals_to_its_surroundings() {
    // The dab's centre (its tip reaches past the canvas) and the clean area it samples.
    for (at, source) in [([58, 32], [30, 32]), ([5, 32], [34, 32]), ([32, 58], [32, 30]), ([32, 5], [32, 34])] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 64, "depth": 8, "mode": "rgb"})).unwrap();
        let mut fill = |x: i32, y: i32, size: i32, color: &str| {
            s.execute("select.rect", json!({"x": x, "y": y, "width": size, "height": size})).unwrap();
            s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
        };
        fill(0, 0, 64, "#808080");
        // Another colour than the surroundings, so a plain copy of the source fails too.
        fill(source[0] - 13, source[1] - 13, 26, "#28a03c");
        // The spot reaches the outermost pixels.
        fill(at[0] - 6, at[1] - 6, 12, "#000000");
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("paint.healingBrush", json!({"points": [at], "source": source, "size": 19, "hardness": 100})).unwrap();
        let doc = &s.active().unwrap().doc;
        let around = Rect::new(at[0] - 10, at[1] - 10, at[0] + 10, at[1] + 10).intersect(&doc.bounds());
        let healed = doc.layers[0].surface().unwrap().read_region(around);
        let off = healed.as_chunks::<4>().0.iter().filter(|px| px[..3].iter().any(|v| (v - 128.0 / 255.0).abs() > 1.5 / 255.0)).count();
        assert_eq!(off, 0, "dab at {at:?}: {off} pixels are not the surrounding grey");
    }
}
