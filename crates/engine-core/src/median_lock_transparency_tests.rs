use photocraft_geom::Rect;
use serde_json::json;

fn picture(locked: bool) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 32, "background": "transparent"})).unwrap();
    s.edit("samples", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 12, 12), &[1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(20, 4, 28, 12), &[0.0, 0.0, 1.0, 0.5]);
        surface.fill_rect(Rect::new(4, 20, 12, 28), &[1.0, 1.0, 1.0, 0.3]);
        surface.write_pixel(24, 23, &[0.0, 1.0, 0.0, 1.0]);
        surface.write_pixel(31, 22, &[0.0, 1.0, 0.0, 0.3]);
        surface.write_pixel(32, 22, &[0.0, 0.0, 1.0, 1.0]);
        surface.write_pixel(33, 22, &[0.0, 1.0, 0.0, 0.3]);
        Ok(())
    })
    .unwrap();
    if locked {
        s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    }
    s
}

fn pixels(s: &crate::Session) -> &photocraft_raster::Surface {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap()
}

#[test]
fn locked_median_counts_partial_pixels_but_ignores_empty_ones() {
    for radius in [1, 3] {
        let mut s = picture(true);
        let before = pixels(&s).clone();
        let reply = s.execute("filter.noise.median", json!({"radius": radius})).unwrap();
        assert_eq!(reply["filter"]["filter"], "median");
        let after = pixels(&s);
        for (x, y) in [(4, 4), (20, 4), (4, 20), (24, 23)] {
            assert_eq!(after.pixel(x, y), before.pixel(x, y));
        }
        assert_eq!(after.pixel(32, 22), [0.0, 1.0, 0.0, 1.0]);
        for y in 0..32 {
            for x in 0..40 {
                assert_eq!(after.pixel(x, y)[3], before.pixel(x, y)[3]);
            }
        }
    }
}

#[test]
fn unlocked_median_can_still_clear_a_corner() {
    let mut s = picture(false);
    s.execute("filter.noise.median", json!({"radius": 1})).unwrap();
    assert_eq!(pixels(&s).pixel(4, 4)[3], 0.0);
    assert_eq!(pixels(&s).pixel(24, 23)[3], 0.0);
}
