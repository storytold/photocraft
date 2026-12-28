use super::*;

fn displayed(s: &Session) -> Vec<[f32; 3]> {
    let doc = &s.active().unwrap().doc;
    let transform = s.color().display_transform(doc).unwrap();
    let surface = doc.layers[0].surface().unwrap();
    (0..doc.size.width as i32)
        .map(|x| {
            let rgba = surface.rgba(x, 0);
            let mut output = [0.0; 16];
            transform.eval(&rgba[..3], &mut output).unwrap();
            [output[0], output[1], output[2]]
        })
        .collect()
}

#[test]
fn gray_to_indexed_keeps_displayed_brightness() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 6, "height": 1, "mode": "gray", "depth": 8})).unwrap();
    s.edit("swatches", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        for (x, gray) in [0, 51, 105, 107, 221, 255].into_iter().enumerate() {
            surface.write_pixel(x as i32, 0, &[gray as f32 / 255.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    let before = displayed(&s);
    s.execute("image.mode.indexedColor", json!({"palette":"exact", "dither":"none"})).unwrap();
    let after = displayed(&s);
    for (a, b) in before.iter().zip(&after) {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() * 255.0 <= 3.0), "{a:?} -> {b:?}");
    }
    let pixels = s.active().unwrap().doc.layers[0].surface().unwrap();
    assert_eq!(pixels.rgba(0, 0)[..3], [0.0; 3]);
    assert_eq!(pixels.rgba(5, 0)[..3], [1.0; 3]);
}

#[test]
fn exact_rgb_keeps_the_stored_color() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1, "height": 1})).unwrap();
    crate::tests::fill_active(&mut s, None, "#3366cc");
    let before = s.active().unwrap().doc.layers[0].surface().unwrap().rgba(0, 0);
    s.execute("image.mode.indexedColor", json!({"palette":"exact", "dither":"none"})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers[0].surface().unwrap().rgba(0, 0), before);
}

#[test]
fn matching_tool_matte_keeps_a_partial_edge_the_same_gray() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "mode": "gray", "background": "transparent"})).unwrap();
    s.tools.foreground = [0.5, 0.5, 0.5, 1.0];
    let doc = &s.active().unwrap().doc;
    let gray = indexed_matte_from_working_rgb(&s, doc, s.tools.foreground).unwrap()[0];
    s.edit("edge", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        surface.write_pixel(0, 0, &[gray, 1.0]);
        surface.write_pixel(1, 0, &[gray, 0.5]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette":"exact", "dither":"none", "matte":"foreground"})).unwrap();
    let pixels = s.active().unwrap().doc.layers[0].surface().unwrap();
    assert!((pixels.rgba(0, 0)[0] - pixels.rgba(1, 0)[0]).abs() <= 1.0 / 255.0);
}
