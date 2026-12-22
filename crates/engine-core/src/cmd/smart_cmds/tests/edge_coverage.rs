use super::*;

/// An opaque placed image scaled down so its edges land on pixel boundaries keeps its border
/// pixels as opaque as its interior, at every depth (#16932).
#[test]
fn a_scaled_down_opaque_source_keeps_its_border_opaque() {
    let image = photocraft_codecs::Image::from_u8(32, 32, photocraft_codecs::ChannelLayout::Rgb, [200, 90, 40].repeat(32 * 32)).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tile.png");
    std::fs::write(&path, &png).unwrap();
    for depth in DEPTHS {
        for scale in [25, 50, 75] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": depth})).unwrap();
            s.execute("file.placeEmbedded", json!({"path": path, "scale": 100, "center": [32, 24], "smartObject": true})).unwrap();
            s.execute("edit.transform", json!({"scaleX": scale, "scaleY": scale, "interpolation": "bicubic"})).unwrap();
            let state = s.active().unwrap();
            let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
            let alpha = |x: i32, y: i32| surface.rgba(x, y)[3];
            let b = surface.content_bounds();
            let (cx, cy) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
            let inside = alpha(cx, cy);
            let border = [(b.x0, cy), (b.x1 - 1, cy), (cx, b.y0), (cx, b.y1 - 1), (b.x0, b.y0), (b.x1 - 1, b.y1 - 1)].map(|(x, y)| alpha(x, y));
            assert!(border.iter().all(|&a| a >= inside), "depth {depth}, {scale} %: border {border:?} fainter than interior {inside} in {b:?}");
        }
    }
}

/// A placement only scaled and moved is drawn as its box with each edge rounded to the nearest
/// whole pixel, solid to the edge and with nothing past it, and Convert to Layers keeps that box.
/// The 0.3 px case was measured in the reference application (#13273); files it saved round an edge
/// the other way too, dropping a row the placement covers less than half of.
#[test]
fn a_scaled_placement_fills_its_box_rounded_to_whole_pixels() {
    let image = photocraft_codecs::Image::from_u8(40, 40, photocraft_codecs::ChannelLayout::Rgb, [200, 90, 40].repeat(40 * 40)).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("square.png");
    std::fs::write(&path, &png).unwrap();
    // The square is 22.2 px wide once scaled, from 20 plus the offset.
    for (offset, x0, x1) in [(0.3, 20, 43), (0.1, 20, 42), (0.7, 21, 43)] {
        for depth in DEPTHS {
            for interpolation in ["bicubic", "bilinear"] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": depth})).unwrap();
                s.execute("file.placeEmbedded", json!({"path": path, "scale": 100, "center": [40, 40], "smartObject": true})).unwrap();
                let transform = json!({"scaleX": 55.5, "scaleY": 55.5, "reference": "topLeft", "dx": offset, "dy": offset, "interpolation": interpolation});
                s.execute("edit.transform", transform).unwrap();
                let check = |s: &Session, what: &str| {
                    let layer = active_layer(s);
                    let surface = layer.surface().unwrap();
                    let case = format!("{what}, offset {offset}, depth {depth}, {interpolation}");
                    assert_eq!(surface.content_bounds(), Rect::new(x0, x0, x1, x1), "{case}");
                    for i in x0..x1 {
                        for (x, y) in [(x0, i), (x1 - 1, i), (i, x0), (i, x1 - 1)] {
                            assert!(surface.rgba(x, y)[3] > 0.99, "{case}: edge pixel ({x}, {y}) is faded");
                        }
                    }
                };
                check(&s, "smart object");
                convert_to_layers(&mut s);
                check(&s, "converted");
            }
        }
    }
}

/// Convert to Layers keeps that border too when a linked mask reveals the contents up to the
/// canvas edge: the mask repeats the canvas edge as the pixels do, instead of fading to its
/// hidden default (#16932).
#[test]
fn converted_layers_keep_a_masked_border_opaque() {
    let mut s = session(8);
    s.edit("setup", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[0.8, 0.35, 0.15, 1.0]);
        let mut m = LayerMask::hide_all();
        m.surface.fill_rect(Rect::new(0, 0, W, H), &[1.0]);
        l.mask = Some(m);
        Ok(())
    })
    .unwrap();
    convert(&mut s);
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50, "interpolation": "bicubic"})).unwrap();
    convert_to_layers(&mut s);
    let l = active_layer(&s);
    let mask = &l.mask.as_ref().expect("the contents keep their mask").surface;
    let b = l.surface().unwrap().content_bounds();
    let coverage = |x: i32, y: i32| l.surface().unwrap().rgba(x, y)[3] * mask.read_region(Rect::new(x, y, x + 1, y + 1))[0];
    let (cx, cy) = ((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2);
    let inside = coverage(cx, cy);
    let border = [(b.x0, cy), (b.x1 - 1, cy), (cx, b.y0), (cx, b.y1 - 1), (b.x0, b.y0), (b.x1 - 1, b.y1 - 1)].map(|(x, y)| coverage(x, y));
    assert!(border.iter().all(|&a| a >= inside - 1e-6), "border {border:?} fainter than interior {inside} in {b:?}");
}
