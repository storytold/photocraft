use super::*;

fn desaturate(depth: u32) -> Vec<[f32; 4]> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "depth": depth, "mode": "rgb"})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, rgb) in [[255, 128, 0], [200, 50, 50], [30, 60, 90], [255, 255, 255]].into_iter().enumerate() {
            let [r, g, b] = rgb.map(|c| c as f32 / 255.0);
            surface.write_pixel(x as i32, 0, &[r, g, b, 0.5]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.adjustments.desaturate", json!({})).unwrap();
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..4).map(|x| surface.rgba(x, 0)).collect()
}

#[test]
fn rgb8_midpoints_round_down_and_preserve_alpha() {
    for (pixel, expected) in desaturate(8).into_iter().zip([127, 125, 60, 255]) {
        assert_eq!(pixel[..3], [expected as f32 / 255.0; 3]);
        assert_eq!((pixel[3] * 255.0).round(), 128.0);
    }
}

#[test]
fn higher_depths_keep_the_fractional_midpoint() {
    for depth in [16, 32] {
        assert!((desaturate(depth)[0][0] - 0.5).abs() < 0.0001);
    }
}
