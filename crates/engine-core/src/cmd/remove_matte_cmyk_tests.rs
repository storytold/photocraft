//! #30602: removing a matte must not round-trip untouched inks through RGB.
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

fn pixels(s: &crate::Session) -> &Surface {
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap()
}

#[test]
fn remove_matte_changes_only_the_semitransparent_cmyk_pixel() {
    let row = Rect::new(0, 0, 3, 1);
    for depth in [8, 16] {
        for command in ["layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 3, "height": 1, "depth": depth, "mode": "cmyk", "background": "transparent"})).unwrap();
            s.edit("ink samples", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for (x, alpha) in [(0, 1.0), (1, 0.0), (2, 0.5)] {
                    surface.write_pixel(x, 0, &[0.18, 0.39, 0.57, 0.14, alpha]);
                }
                Ok(())
            })
            .unwrap();

            // Only the soft edge should follow the existing RGB calculation, at the stored opacity.
            let mut expected = pixels(&s).clone();
            let [r, g, b, a] = expected.rgba(2, 0);
            let background = if command == "layer.matting.removeWhiteMatte" { 1.0 - a } else { 0.0 };
            let unmatte = |v: f32| ((v - background) / a).clamp(0.0, 1.0);
            let edge = photocraft_raster::from_rgba(&expected.format(), [unmatte(r), unmatte(g), unmatte(b), a]);
            expected.write_pixel(2, 0, &edge);

            s.execute(command, json!({})).unwrap();
            assert_eq!(pixels(&s).read_region(row), expected.read_region(row), "{command} at {depth} bits");
        }
    }
}
