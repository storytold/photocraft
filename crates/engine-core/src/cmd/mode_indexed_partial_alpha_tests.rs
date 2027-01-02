//! Indexed Color with Transparency on leaves no half-transparent pixel behind (#29062).

use super::*;

/// A two-pixel red layer with the given alphas, converted with `params`.
fn convert(alphas: [f32; 2], params: Value) -> Session {
    convert_in(("rgb", 8), alphas, params)
}

fn convert_in((mode, depth): (&str, u32), alphas: [f32; 2], params: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, alpha) in (0..).zip(alphas) {
            surf.fill_rect(photocraft_geom::Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, alpha]));
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", params).unwrap();
    s
}

fn pixel(s: &Session, x: i32) -> [f32; 4] {
    s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, 0)
}

#[test]
fn soft_pixels_become_solid_without_a_clear_pixel() {
    for dither in ["none", "diffusion", "pattern", "noise"] {
        for matte in [None, Some("none")] {
            let mut params = json!({"palette": "exact", "forced": "none", "dither": dither, "transparency": true});
            if let Some(matte) = matte {
                params["matte"] = json!(matte);
            }
            let s = convert([0.8, 0.8], params);
            for x in 0..2 {
                assert_eq!(pixel(&s, x), [1.0, 0.0, 0.0, 1.0], "{dither} {matte:?}");
            }
            let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
            assert_eq!(table.colors, vec![[255, 0, 0]]);
            assert_eq!(table.transparent, None);
        }
    }
}

#[test]
fn a_pixel_below_half_still_becomes_clear() {
    let s = convert([0.8, 0.2], json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true}));
    assert_eq!(pixel(&s, 0), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(pixel(&s, 1)[3], 0.0);
}

#[test]
fn a_32_bit_image_keeps_its_soft_alpha() {
    // RGB and Grayscale at 32 bit are greyed for Indexed Color (#30414); CMYK at 32 bit is not.
    let s = convert_in(("cmyk", 32), [0.8, 0.8], json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true}));
    for x in 0..2 {
        assert!((pixel(&s, x)[3] - 0.8).abs() < 0.01, "{:?}", pixel(&s, x));
    }
}
