use super::*;

/// Measured in the reference application (#28926): the selected part (140,90)-(220,180) of a layer
/// enlarged to 173 % about its centre lands on 111,57-249,213 with hard edges, at every depth.
#[test]
fn a_scaled_selection_lands_on_whole_pixels_with_hard_edges() {
    for depth in [8, 16, 32] {
        for interpolation in ["bilinear", "bicubic"] {
            let what = format!("{depth} bit {interpolation}");
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 400, "height": 300, "depth": depth, "background": "transparent"})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            s.edit("Test pattern", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                surface.fill_rect(Rect::new(100, 75, 300, 225), &[0.0, 0.0, 1.0, 1.0]);
                surface.fill_rect(Rect::new(140, 90, 220, 180), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x": 140, "y": 90, "width": 80, "height": 90})).unwrap();
            s.execute("edit.transform", json!({"scaleX": 173, "scaleY": 173, "reference": "center", "interpolation": interpolation})).unwrap();
            let st = s.active().unwrap();
            let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            let landed = Rect::new(111, 57, 249, 213);
            let around = Rect::new(105, 50, 255, 220);
            for (i, p) in layer.read_region(around).chunks_exact(4).enumerate() {
                let (x, y) = (around.x0 + i as i32 % 150, around.y0 + i as i32 / 150);
                // The scaled red, the layer's own blue beside it, or nothing: never a mix.
                let want = if landed.contains(x, y) {
                    [1.0, 0.0, 0.0, 1.0]
                } else if y >= 75 {
                    [0.0, 0.0, 1.0, 1.0]
                } else {
                    [0.0; 4]
                };
                let same = (p[3] - want[3]).abs() < 1e-3 && (want[3] == 0.0 || p.iter().zip(want).all(|(a, b)| (a - b).abs() < 1.0 / 255.0));
                assert!(same, "{what}: ({x}, {y}) is {p:?}, not {want:?}");
            }
        }
    }
}
