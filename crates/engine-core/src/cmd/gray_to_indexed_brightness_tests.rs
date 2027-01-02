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

/// The dialog's Exact shows the size of the table the command makes, also where the conversion to RGB merges grays (#29024).
#[test]
fn the_counted_colours_are_those_of_the_exact_table() {
    for mode in ["gray", "rgb"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 256, "height": 1, "mode": mode, "depth": 8})).unwrap();
        s.edit("gradient", |doc, _| {
            let gray = doc.mode == ColorMode::Grayscale;
            let surface = doc.layers[0].surface_mut().unwrap();
            for x in 0..256 {
                let v = x as f32 / 255.0;
                let px: &[f32] = if gray { &[v, 1.0] } else { &[v, v, v, 1.0] };
                surface.write_pixel(x, 0, px);
            }
            Ok(())
        })
        .unwrap();
        let counted = image_colors(&s).unwrap().count();
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
        let surface = s.active().unwrap().doc.layers[0].surface().unwrap();
        let made: std::collections::HashSet<_> = (0..256).map(|x| surface.rgba(x, 0).map(f32::to_bits)).collect();
        assert_eq!(counted, made.len(), "{mode}");
    }
}

/// An image the command refuses for its size is not read either.
#[test]
fn the_colours_of_an_image_too_large_to_convert_are_not_counted() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30_000, "height": 30_000})).unwrap();
    assert!(image_colors(&s).is_none());
    assert!(s.execute("image.mode.indexedColor", json!({"palette": "exact"})).is_err());
}

/// A clear pixel gives the same answer in the first band and in a later one, which too many colours leave unread (#29024).
#[test]
fn a_clear_pixel_counts_the_same_wherever_it_is() {
    let side = 3000;
    assert!(photocraft_compose::band_rows_for(side as u32, 0) < side, "more than one band");
    for (colors, counted) in [(300, Some(257)), (200, None)] {
        for clear in [1, side - 1] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": side, "height": side, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
            s.execute("layer.new.layerFromBackground", json!({})).unwrap();
            s.edit("fixture", |doc, _| {
                let surface = doc.layers[0].surface_mut().unwrap();
                for i in 0..colors {
                    surface.write_pixel(i, 0, &[(i % 256) as f32 / 255.0, (i / 256) as f32, 0.0, 1.0]);
                }
                surface.write_pixel(0, clear, &[0.0; 4]);
                Ok(())
            })
            .unwrap();
            assert_eq!(image_colors(&s).map(|c| c.count()), counted, "{colors} colours, clear pixel in row {clear}");
        }
    }
}

/// The command drops a floating selection before it counts: the hole adds the background colour, and the piece hides what
/// it covers (#29024).
#[test]
fn a_floating_selection_counts_where_it_drops() {
    for (colors, background, counted) in [(256, [0.0, 0.0, 1.0, 1.0], 257), (257, [0.0, 0.0, 0.0, 1.0], 256)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 257, "height": 1, "mode": "rgb", "depth": 8})).unwrap();
        s.edit("fixture", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            for x in 0..257 {
                let i = x % colors;
                surface.write_pixel(x, 0, &[(i % 256) as f32 / 255.0, (i / 256) as f32, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
        s.tools.background = background;
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
        // For 256 colours the black pixel leaves the canvas, and its hole is a new colour. For 257 it lands on the last one.
        let (dx, dy) = if colors == 256 { (0, 1) } else { (256, 0) };
        s.execute("select.float", json!({"dx": dx, "dy": dy})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        assert_eq!(image_colors(&s).map(|c| c.count()), Some(counted), "{colors} colours");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some() && st.history.past_len() == steps, "counting drops nothing");
        let exact = s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"}));
        assert_eq!(exact.is_ok(), counted <= 256, "{colors} colours: {exact:?}");
    }
}
