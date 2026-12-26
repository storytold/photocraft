use super::*;

fn bands(command: &str, outliers: i32, height: i32) -> [u8; 2] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": height, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("bands", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        for (area, gray) in [
            (Rect::new(0, 0, 100, height), 80),
            (Rect::new(100, 0, 200, height), 160),
            (Rect::new(0, 0, outliers, 1), 0),
            (Rect::new(100, 0, 100 + outliers, 1), 255),
        ] {
            let v = gray as f32 / 255.0;
            surface.fill_rect(area, &[v, v, v, 1.0]);
        }
        Ok(())
    }).unwrap();
    s.execute(command, json!({})).unwrap();
    let surface = s.active().unwrap().doc.layers[0].surface().unwrap();
    [50, 150].map(|x| (surface.rgba(x, height / 2)[0] * 255.0).round() as u8)
}

#[test]
fn auto_tone_clips_more_outliers_than_auto_contrast() {
    assert_eq!(bands("image.autoTone", 41, 100), [0, 255]);
    assert_eq!(bands("image.autoTone", 42, 100), [80, 160]);
    assert_eq!(bands("image.autoContrast", 20, 100), [0, 255]);
    assert_eq!(bands("image.autoContrast", 21, 100), [80, 160]);
    assert_eq!(bands("image.autoColor", 21, 100), [80, 160]);
    assert_eq!(bands("image.autoTone", 11, 50), [80, 160]);
}
