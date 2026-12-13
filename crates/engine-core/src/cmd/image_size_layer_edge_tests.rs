//! #13857: half-size Bicubic reduction of transparent layer edges.
use super::*;

#[test]
fn image_size_and_fit_image_keep_the_measured_bicubic_layer_edges() {
    for (command, params) in
        [("image.imageSize", json!({"width": 200, "height": 150, "resample": "bicubic"})), ("file.automate.fitImage", json!({"width": 200, "height": 200}))]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300, "depth": 8, "background": "white"})).unwrap();
        s.edit("Paint background corners", |doc, active| {
            let background = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            background.fill_rect(Rect::from_xywh(0, 0, 100, 100), &[1.0, 0.0, 0.0, 1.0]);
            background.fill_rect(Rect::from_xywh(300, 200, 100, 100), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        s.edit("Paint green square", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            layer.fill_rect(Rect::from_xywh(175, 125, 50, 50), &[0.0, 1.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();

        s.execute(command, params).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.size, Size::new(200, 150), "{command}");
        let top = doc.layers.iter().find(|layer| layer.name == "Top").unwrap().surface().unwrap();
        assert_eq!(top.covered_bounds(), Rect::from_xywh(87, 62, 26, 26), "{command}");
        let flat = photocraft_compose::flatten(doc);
        for (x, y, expected) in [
            (87, 75, [64, 255, 64]),
            (88, 75, [0, 255, 0]),
            (111, 75, [0, 255, 0]),
            (112, 75, [64, 255, 64]),
            (113, 75, [255, 255, 255]),
            (100, 62, [64, 255, 64]),
            (100, 86, [0, 255, 0]),
            (100, 87, [64, 255, 64]),
            (100, 88, [255, 255, 255]),
            (87, 62, [112, 255, 112]),
            (112, 87, [112, 255, 112]),
            (49, 10, [255, 15, 15]),
            (50, 10, [255, 240, 240]),
        ] {
            let actual = flat.px[y * flat.rect.width() as usize + x];
            assert!(
                actual.iter().zip(expected).all(|(got, want)| (got * 255.0 - want as f32).abs() <= 2.0),
                "{command} at ({x}, {y}): {actual:?} vs {expected:?}"
            );
        }
    }
}
