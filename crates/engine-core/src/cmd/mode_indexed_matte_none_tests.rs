//! Indexed Color with no matte and Transparency off cuts soft edges at half alpha (#29061).

use super::*;

const BLUE: [u8; 3] = [20, 60, 220];
const WHITE: [u8; 3] = [255, 255, 255];
const ALPHAS: [u8; 5] = [255, 128, 127, 64, 0];

/// One row of blue pixels, one for each of `ALPHAS`.
fn soft_edge() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": ALPHAS.len(), "height": 1, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, alpha) in (0..).zip(ALPHAS) {
            let [r, g, b] = BLUE.map(|v| f32::from(v) / 255.0);
            let pixel = photocraft_raster::from_rgba(&fmt, [r, g, b, f32::from(alpha) / 255.0]);
            surf.write_region(Rect::new(x, 0, x + 1, 1), &pixel);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The converted row, 8 bits a channel.
fn row(s: &Session) -> [[u8; 4]; 5] {
    let surface = s.active().unwrap().doc.layers[0].surface().unwrap();
    [0, 1, 2, 3, 4].map(|x| surface.rgba(x, 0).map(|v| (v * 255.0).round() as u8))
}

#[test]
fn soft_edge_becomes_hard_without_blended_shades() {
    for dither in ["none", "diffusion", "pattern", "noise"] {
        // Leaving `matte` out is the same as "none".
        for matte in [None, Some("none")] {
            let mut s = soft_edge();
            let mut params = json!({"palette": "exact", "forced": "none", "dither": dither, "transparency": false});
            if let Some(matte) = matte {
                params["matte"] = json!(matte);
            }
            s.execute("image.mode.indexedColor", params).unwrap();
            let table = s.active().unwrap().doc.color_table.clone().unwrap();
            assert_eq!(table.transparent, None);
            let mut colors = table.colors;
            colors.sort_unstable();
            assert_eq!(colors, vec![BLUE, WHITE], "{dither}");
            let expected = [BLUE, BLUE, WHITE, WHITE, WHITE].map(|[r, g, b]| [r, g, b, 255]);
            assert_eq!(row(&s), expected, "{dither}");
        }
    }
}

#[test]
fn other_palettes_cut_the_edge_at_the_same_alpha() {
    for palette in ["systemMac", "systemWindows", "web", "adaptive", "perceptual", "selective"] {
        let mut s = soft_edge();
        s.execute("image.mode.indexedColor", json!({"palette": palette, "forced": "none", "dither": "none", "transparency": false, "matte": "none"})).unwrap();
        let [opaque, half, below, faint, clear] = row(&s);
        assert_eq!(half, opaque, "{palette}: the full colour from half alpha up");
        assert_eq!([below, faint, clear], [[255; 4]; 3], "{palette}: white below half alpha");
    }
}
