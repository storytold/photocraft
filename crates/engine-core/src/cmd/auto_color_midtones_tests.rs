//! Image › Auto Color midtone neutralisation (#30432).
use super::*;

fn rgb8(s: &Session, x: i32, y: i32) -> [i32; 3] {
    let p = s.active().unwrap().doc.layers[0].surface().unwrap().pixel(x, y);
    [(p[0] * 255.0).round() as i32, (p[1] * 255.0).round() as i32, (p[2] * 255.0).round() as i32]
}

fn rgba8(s: &Session, layer: usize, x: i32, y: i32) -> [i32; 4] {
    let p = s.active().unwrap().doc.layers[layer].surface().unwrap().pixel(x, y);
    [(p[0] * 255.0).round() as i32, (p[1] * 255.0).round() as i32, (p[2] * 255.0).round() as i32, (p[3] * 255.0).round() as i32]
}

fn assert_within_two(got: [i32; 3], want: [i32; 3], ctx: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2), "{ctx}: got {got:?}, want {want:?} (±2)");
}

fn bands_doc(bands: [[u8; 3]; 4], bits16: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    if bits16 {
        s.execute("image.mode.bits16", json!({})).unwrap();
    }
    s.edit("bands", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (i, [r, g, b]) in bands.into_iter().enumerate() {
            let x0 = i as i32 * 50;
            surf.fill_rect(Rect::new(x0, 0, x0 + 50, 100), &[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn auto_color_neutralises_bands_in_8_bit_and_16_bit() {
    let bands = [[60, 50, 40], [100, 85, 70], [140, 120, 100], [180, 160, 140]];
    let want = [[0, 0, 0], [74, 81, 88], [162, 162, 162], [255, 255, 255]];
    for bits16 in [false, true] {
        let mut s = bands_doc(bands, bits16);
        s.execute("image.autoColor", json!({})).unwrap();
        let depth = if bits16 { "16-bit" } else { "8-bit" };
        for (i, expected) in want.into_iter().enumerate() {
            assert_within_two(rgb8(&s, i as i32 * 50 + 25, 50), expected, &format!("{depth} band {}", i + 1));
        }
    }
}

#[test]
fn auto_color_two_colour_transparent_layer_preserves_highlight_hue_and_alpha() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 60, "background": "transparent"})).unwrap();
    s.edit("two-colour transparent layer", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        // 40x40 opaque patch of (120, 100, 80) with a 10x10 square of (160, 130, 100), surrounded by transparent pixels.
        surf.fill_rect(Rect::new(10, 10, 50, 50), &[120.0 / 255.0, 100.0 / 255.0, 80.0 / 255.0, 1.0]);
        surf.fill_rect(Rect::new(20, 20, 30, 30), &[160.0 / 255.0, 130.0 / 255.0, 100.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.autoColor", json!({})).unwrap();
    let dark = rgba8(&s, 0, 15, 15);
    let light = rgba8(&s, 0, 25, 25);
    let clear = rgba8(&s, 0, 5, 5);
    assert_within_two([dark[0], dark[1], dark[2]], [0, 0, 0], "dark colour");
    assert_eq!(dark[3], 255, "dark pixel stays opaque");
    assert_within_two([light[0], light[1], light[2]], [255, 128, 64], "light colour");
    assert_eq!(light[3], 255, "light pixel stays opaque");
    assert_eq!(clear[3], 0, "transparent pixels stay transparent");
}

#[test]
fn auto_color_selection_over_first_two_bands_leaves_other_bands_unchanged() {
    let bands = [[60, 50, 40], [100, 85, 70], [140, 120, 100], [180, 160, 140]];
    let mut s = bands_doc(bands, false);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    s.execute("image.autoColor", json!({})).unwrap();
    assert_within_two(rgb8(&s, 25, 50), [0, 0, 0], "selected band 1");
    assert_within_two(rgb8(&s, 75, 50), [255, 255, 255], "selected band 2");
    assert_eq!(rgb8(&s, 125, 50), [140, 120, 100], "unselected band 3 unchanged");
    assert_eq!(rgb8(&s, 175, 50), [180, 160, 140], "unselected band 4 unchanged");
}

#[test]
fn auto_color_follows_shifted_image_values() {
    let shifted = [[80, 70, 60], [120, 105, 90], [160, 140, 120], [200, 180, 160]];
    let want = [[0, 0, 0], [74, 81, 88], [162, 162, 162], [255, 255, 255]];
    let mut s = bands_doc(shifted, false);
    s.execute("image.autoColor", json!({})).unwrap();
    for (i, expected) in want.into_iter().enumerate() {
        assert_within_two(rgb8(&s, i as i32 * 50 + 25, 50), expected, &format!("shifted band {}", i + 1));
    }
}

#[test]
fn auto_color_32_bit_keeps_previous_median_gamma_behaviour() {
    let bands: [[u8; 3]; 4] = [[60, 50, 40], [100, 85, 70], [140, 120, 100], [180, 160, 140]];
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.edit("bands 32-bit", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (i, [r, g, b]) in bands.into_iter().enumerate() {
            let x0 = i as i32 * 50;
            surf.fill_rect(Rect::new(x0, 0, x0 + 50, 100), &[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.autoColor", json!({})).unwrap();
    let want = [[0, 0, 0], [53, 81, 115], [143, 162, 182], [255, 255, 255]];
    for (i, expected) in want.into_iter().enumerate() {
        assert_within_two(rgb8(&s, i as i32 * 50 + 25, 50), expected, &format!("32-bit band {}", i + 1));
    }
}

#[test]
fn auto_color_32_bit_flat_channel_keeps_prior_adjacent_endpoints() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.edit("flat 32-bit fill", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let v = 100.0 / 255.0;
        surf.fill_rect(Rect::new(0, 0, 32, 32), &[v, v, v, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.autoColor", json!({})).unwrap();
    assert_eq!(rgb8(&s, 16, 16), [0, 0, 0], "uniform 32-bit fill maps to black under prior adjacent-endpoint clip_points");
}
