use super::*;

#[test]
fn auto_tone_and_contrast_stretch_only_lab_lightness() {
    for command in ["image.autoTone", "image.autoContrast"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 8, "mode": "lab", "depth": 8})).unwrap();
        s.edit("bands", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            for (i, [l, a, b]) in [[55, 3, 9], [95, 4, 11], [132, 6, 14], [172, 5, 14]].into_iter().enumerate() {
                let x = i as i32 * 10;
                let samples = [l as f32 / 255.0, (a + 128) as f32 / 255.0, (b + 128) as f32 / 255.0, 1.0];
                surface.fill_rect(Rect::new(x, 0, x + 10, 8), &samples);
            }
            Ok(())
        })
        .unwrap();
        let before = s.active().unwrap().doc.layers[0].surface().unwrap().clone();
        s.execute(command, json!({})).unwrap();
        let after = s.active().unwrap().doc.layers[0].surface().unwrap();
        for x in 0..40 {
            let expected = [0.0, 34.1, 65.9, 100.0][x as usize / 10];
            for y in 0..8 {
                let pixel = after.pixel(x, y);
                assert!((pixel[0] * 100.0 - expected).abs() <= 1.0, "{command}: {pixel:?}");
                assert_eq!(pixel[1..], before.pixel(x, y)[1..]);
            }
        }
    }
}
