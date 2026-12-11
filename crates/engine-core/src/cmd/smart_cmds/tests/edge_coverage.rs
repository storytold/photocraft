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
