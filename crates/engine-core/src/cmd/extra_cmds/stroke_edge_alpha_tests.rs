//! #26654: Edit › Stroke with no selection weights the band by the layer's own alpha, as measured in the
//! reference application: a 50 % edge gets a 50 % stroke.

use serde_json::json;

use crate::Session;

/// Strokes a transparent document whose layer has the colour `pixel(x, y)`, with no selection.
fn stroked((w, h): (i32, i32), pixel: impl Fn(i32, i32) -> [f32; 4], width: i32, location: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            surf.fill_rect(photocraft_geom::Rect::new(x, y, x + 1, y + 1), &photocraft_raster::from_rgba(&fmt, pixel(x, y)));
        }
        Ok(())
    })
    .unwrap();
    s.execute("edit.stroke", json!({"width": width, "location": location, "color": "#c81e1e"})).unwrap();
    s
}

fn at(s: &Session, x: i32, y: i32) -> [i32; 4] {
    let d = s.active().unwrap();
    let p = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    p.map(|v| (v * 255.0).round() as i32)
}

/// The issue's document at a tenth of its size: opaque red beside 50 % blue, the lower half empty.
#[test]
fn a_half_transparent_edge_gets_a_half_strength_stroke() {
    let pixel = |x: i32, y: i32| match (x < 20, y < 15) {
        (_, false) => [0.0; 4],
        (true, _) => [1.0, 0.0, 0.0, 1.0],
        (false, _) => [0.0, 128.0 / 255.0, 1.0, 0.5],
    };
    let s = stroked((40, 30), pixel, 4, "center");
    for ((x, y), want) in [((0, 0), [200, 30, 30, 255]), ((1, 1), [200, 30, 30, 255]), ((20, 15), [200, 30, 30, 255]), ((39, 14), [133, 62, 105, 192])] {
        let got = at(&s, x, y);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "({x}, {y}): {got:?} vs the reference's {want:?}");
    }
}

/// A soft edge: alpha rises by 1/8 per pixel from x 5 to 1 at x 12. The alphas follow by hand from the
/// rule, `a + (1 − a) · min(largest within the outer reach, 1 − smallest within the inner reach)`.
#[test]
fn a_soft_edge_is_weighted_along_its_falloff() {
    let ramp = |x: i32, _: i32| [0.0, 0.0, 1.0, ((x - 4) as f32 / 8.0).clamp(0.0, 1.0)];
    for (location, want) in [
        ("center", [(2, 0), (3, 32), (5, 116), (8, 223), (11, 235)]),
        ("inside", [(2, 0), (3, 0), (5, 60), (8, 191), (11, 243)]),
        ("outside", [(2, 64), (3, 96), (5, 171), (8, 191), (11, 227)]),
    ] {
        let s = stroked((24, 12), ramp, 4, location);
        for (x, alpha) in want {
            let got = at(&s, x, 6)[3];
            assert!((got - alpha).abs() <= 1, "{location}, x {x}: alpha {got}, want {alpha}");
        }
    }
}

/// The band does not jump when a layer is a hair short of opaque: on a curve it is the opaque layer's band.
#[test]
fn a_nearly_opaque_disc_strokes_like_an_opaque_one() {
    let disc = |a: f32| move |x: i32, y: i32| [0.0, 0.0, 1.0, if (x - 16).pow(2) + (y - 16).pow(2) <= 90 { a } else { 0.0 }];
    let [nearly, opaque] = [254.0 / 255.0, 1.0].map(|a| stroked((32, 32), disc(a), 7, "center"));
    for (x, y) in (0..32).flat_map(|y| (0..32).map(move |x| (x, y))) {
        let (n, o) = (at(&nearly, x, y), at(&opaque, x, y));
        assert!(n.iter().zip(o).all(|(n, o)| (n - o).abs() <= 2), "({x}, {y}): {n:?} vs {o:?}");
    }
}
