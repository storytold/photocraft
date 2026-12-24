use super::*;

/// An opaque placed image scaled down so its edges land on pixel boundaries keeps its border
/// pixels as opaque as its interior, at every depth, with Bicubic (#16932).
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
            s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Bicubic);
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

/// A placement only scaled and moved is drawn in its box snapped out to whole pixels and nothing
/// past it. Measured in the reference application (#13273): a 40 x 40 px square scaled 55.5 %
/// from its top-left at a 0.3 px offset covers exactly x and y 20..=42, transparent outside.
#[test]
fn a_scaled_placement_draws_nothing_past_its_snapped_box() {
    let image = photocraft_codecs::Image::from_u8(40, 40, photocraft_codecs::ChannelLayout::Rgb, [200, 90, 40].repeat(40 * 40)).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("square.png");
    std::fs::write(&path, &png).unwrap();
    for depth in DEPTHS {
        for interpolation in ["bicubic", "bilinear"] {
            let mut s = crate::session();
            s.edit_prefs(|p| {
                p.general.image_interpolation =
                    if interpolation == "bicubic" { crate::prefs::Interpolation::Bicubic } else { crate::prefs::Interpolation::Bilinear }
            });
            s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": depth})).unwrap();
            s.execute("file.placeEmbedded", json!({"path": path, "scale": 100, "center": [40, 40], "smartObject": true})).unwrap();
            s.execute("edit.transform", json!({"scaleX": 55.5, "scaleY": 55.5, "reference": "topLeft", "dx": 0.3, "dy": 0.3, "interpolation": interpolation}))
                .unwrap();
            let state = s.active().unwrap();
            let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
            let b = surface.content_bounds();
            assert_eq!(b, Rect::new(20, 20, 43, 43), "depth {depth}, {interpolation}: drawn outside the snapped box");
            for i in 20..=42 {
                for (x, y) in [(20, i), (42, i), (i, 20), (i, 42)] {
                    assert!(surface.rgba(x, y)[3] > 0.0, "depth {depth}, {interpolation}: edge pixel ({x}, {y}) of the box left empty");
                }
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
    s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Bicubic);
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
