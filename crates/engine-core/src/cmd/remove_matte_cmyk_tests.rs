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

            let before = pixels(&s).read_region(row);
            s.execute(command, json!({})).unwrap();
            let after = pixels(&s).read_region(row);
            assert_eq!(&after[..10], &before[..10], "{command} at {depth} bits changed opaque or hidden inks");
            assert_eq!(after[14], before[14], "{command} at {depth} bits changed the edge opacity");
            assert_ne!(&after[10..14], &before[10..14], "{command} at {depth} bits left the edge matted");
        }
    }
}
