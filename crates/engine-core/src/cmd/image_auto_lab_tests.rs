use super::*;

/// An 8-bit Lab document whose one layer holds four bands of `[L, a, b]` bytes, a and b around 128.
fn lab_bands(bands: [[i32; 3]; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 8, "mode": "lab", "depth": 8})).unwrap();
    s.edit("bands", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        for (i, [l, a, b]) in bands.into_iter().enumerate() {
            let x = i as i32 * 10;
            let samples = [l as f32 / 255.0, (a + 128) as f32 / 255.0, (b + 128) as f32 / 255.0, 1.0];
            surface.fill_rect(Rect::new(x, 0, x + 10, 8), &samples);
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn auto_tone_and_contrast_stretch_only_lab_lightness() {
    for command in ["image.autoTone", "image.autoContrast"] {
        let mut s = lab_bands([[55, 3, 9], [95, 4, 11], [132, 6, 14], [172, 5, 14]]);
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

#[test]
fn find_dark_and_light_colors_keeps_its_own_algorithm_in_lab() {
    let bands = [[55, 40, -30], [95, -20, 25], [132, 30, 45], [172, -35, -10]];
    let result = |p: Value| {
        let mut s = lab_bands(bands);
        s.execute("image.autoTone", p).unwrap();
        s.active().unwrap().doc.layers[0].surface().unwrap().clone()
    };
    let lightness_only = result(json!({}));
    let dark_light = result(json!({"algorithm": "darkLight"}));
    assert_ne!(dark_light, lightness_only, "Find Dark & Light Colors took the lightness-only stretch");
}

#[test]
fn auto_tone_and_contrast_work_on_an_embedded_smart_object_in_lab() {
    for command in ["image.autoTone", "image.autoContrast"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "mode": "lab", "depth": 8})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, None, "#786450");
        crate::tests::fill_active(&mut s, Some(Rect::new(8, 8, 16, 16)), "#a08264");
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let smart = |s: &Session| {
            let LayerContent::Smart(sm) = &active_layer(s).unwrap().content else { panic!("expected smart object") };
            sm.clone()
        };
        let before = smart(&s);
        assert!(s.is_enabled(command));
        s.execute(command, json!({})).unwrap();
        let after = smart(&s);
        assert_eq!(after.source, before.source, "{command}");
        assert_ne!(after.cache, before.cache, "{command} left the rendered pixels as they were");
        assert!(s.undo());
        assert_eq!(smart(&s), before);
    }
}
