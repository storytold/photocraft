//! #26654: Edit › Stroke with no selection weights the band by the layer's own alpha, as measured
//! in the reference application: a 50 % edge gets a 50 % stroke. Fully opaque layers and strokes of
//! a selection keep today's result.

use serde_json::json;

use crate::Session;

/// The issue's 400 × 300 RGB 8-bit document on a transparent background: one pixel layer with
/// opaque red at 0,0–200,150 and 50 % blue (0, 128, 255) at 200,0–400,150; the lower half empty.
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 200, 150), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        surf.fill_rect(photocraft_geom::Rect::new(200, 0, 400, 150), &photocraft_raster::from_rgba(&fmt, [0.0, 128.0 / 255.0, 1.0, 0.5]));
        Ok(())
    })
    .unwrap();
    s
}

fn stroke(s: &mut Session) {
    s.execute("edit.stroke", json!({"width": 4, "location": "center", "color": "#c81e1e"})).unwrap();
}

fn at(s: &Session, x: i32, y: i32) -> [i32; 4] {
    let d = s.active().unwrap();
    let p = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    p.map(|v| (v * 255.0).round() as i32)
}

fn near(got: [i32; 4], want: [i32; 4]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1)
}

#[test]
fn a_half_transparent_edge_gets_a_half_strength_stroke() {
    let mut s = document();
    stroke(&mut s);
    for ((x, y), want) in [((0, 0), [200, 30, 30, 255]), ((1, 1), [200, 30, 30, 255]), ((200, 150), [200, 30, 30, 255]), ((399, 149), [133, 62, 105, 192])] {
        let got = at(&s, x, y);
        assert!(near(got, want), "({x}, {y}): {got:?} vs the reference's {want:?}");
    }
}

#[test]
fn a_fully_opaque_layer_keeps_todays_stroke() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let red = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(photocraft_geom::Rect::new(10, 10, 40, 30), &red);
        Ok(())
    })
    .unwrap();
    stroke(&mut s);
    // Center, 4 px: two pixels outside and two inside the edge, at full strength.
    for (x, y) in [(8, 20), (9, 20), (10, 20), (11, 20), (39, 20), (41, 20)] {
        assert_eq!(at(&s, x, y), [200, 30, 30, 255], "({x}, {y})");
    }
    assert_eq!(at(&s, 12, 20), [255, 0, 0, 255], "inside the band the red is untouched");
    assert_eq!(at(&s, 7, 20)[3], 0, "past the band nothing is painted");
}

#[test]
fn a_selection_is_stroked_as_before() {
    let mut s = document();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 50, "y": 180, "width": 100, "height": 60})).unwrap();
    stroke(&mut s);
    assert_eq!(at(&s, 100, 180), [200, 30, 30, 255]);
    assert_eq!(at(&s, 100, 200)[3], 0, "inside the selection, away from its edge");
}

/// One stroke of a 60 × 40 transparent document whose layer has the alpha `alpha(x, y)`, in the issue's blue.
fn stroked(alpha: impl Fn(i32, i32) -> f32, width: i32, location: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, y) in (0..40).flat_map(|y| (0..60).map(move |x| (x, y))) {
            let blue = photocraft_raster::from_rgba(&fmt, [0.0, 128.0 / 255.0, 1.0, alpha(x, y)]);
            surf.fill_rect(photocraft_geom::Rect::new(x, y, x + 1, y + 1), &blue);
        }
        Ok(())
    })
    .unwrap();
    s.execute("edit.stroke", json!({"width": width, "location": location, "color": "#c81e1e"})).unwrap();
    s
}

/// Red and alpha at x on the row through the middle, against the values given (within 1).
fn check(s: &Session, case: &str, want: &[(i32, [i32; 2])]) {
    for &(x, [red, alpha]) in want {
        let got = at(s, x, 20);
        assert!((got[0] - red).abs() <= 1 && (got[3] - alpha).abs() <= 1, "{case}, x {x}: {got:?}, the reference has red {red}, alpha {alpha}");
    }
}

/// The reference's 4 px Center strokes of an area of one alpha (from x 20 on): just outside the edge,
/// just inside it and deep in the area, which is painted all the way through.
#[test]
fn a_center_stroke_has_the_strength_of_the_edge_at_every_alpha() {
    for (percent, outside, band, deep) in
        [(25, [200, 64], [115, 112], [115, 112]), (50, [200, 128], [133, 192], [133, 191]), (75, [200, 191], [160, 239], [62, 207])]
    {
        let s = stroked(|x, _| if x >= 20 { percent as f32 / 100.0 } else { 0.0 }, 4, "center");
        check(&s, &format!("{percent} %"), &[(18, outside), (19, outside), (20, band), (21, band), (40, deep)]);
        assert_eq!(at(&s, 17, 20)[3], 0, "{percent} %: nothing past the outer reach");
    }
}

/// At 75 % the band (weight 0.75) and the area behind it (0.25) differ, so the reach shows on each side.
#[test]
fn inside_and_outside_weight_their_own_side_of_the_edge() {
    let three_quarters = |x: i32, _: i32| if x >= 20 { 0.75 } else { 0.0 };
    let s = stroked(three_quarters, 4, "inside");
    check(&s, "inside", &[(20, [160, 239]), (23, [160, 239]), (24, [62, 207])]);
    assert_eq!(at(&s, 19, 20)[3], 0, "Inside paints nothing outside");
    let s = stroked(three_quarters, 4, "outside");
    check(&s, "outside", &[(16, [200, 191]), (19, [200, 191]), (20, [62, 207])]);
    assert_eq!(at(&s, 15, 20)[3], 0, "nothing past the outer reach");
}

/// A soft edge: alpha rises by 1/8 per pixel from x 13 to 1 at x 20. The alphas follow by hand from the
/// rule, `a + (1 − a) · min(largest within the outer reach, 1 − smallest within the inner reach)`.
#[test]
fn a_soft_edge_is_weighted_along_its_falloff() {
    let ramp = |x: i32, _: i32| ((x - 12) as f32 / 8.0).clamp(0.0, 1.0);
    for (location, want) in [
        ("center", [(10, 0), (11, 32), (13, 116), (16, 223), (19, 235)]),
        ("inside", [(10, 0), (11, 0), (13, 60), (16, 191), (19, 243)]),
        ("outside", [(10, 64), (11, 96), (13, 171), (16, 191), (19, 227)]),
    ] {
        let s = stroked(ramp, 4, location);
        for (x, alpha) in want {
            let got = at(&s, x, 20)[3];
            assert!((got - alpha).abs() <= 1, "{location}, x {x}: alpha {got}, want {alpha}");
        }
    }
}

/// The band's outline does not jump when a layer is a hair short of opaque: along curves and at narrow and
/// wide, odd and even widths it is the opaque layer's band.
#[test]
fn a_nearly_opaque_shape_strokes_like_an_opaque_one() {
    let disc = |a: f32| move |x: i32, y: i32| if (x - 30).pow(2) + (y - 20).pow(2) <= 150 { a } else { 0.0 };
    for location in ["inside", "center", "outside"] {
        for width in [1, 2, 3, 6, 9] {
            let (nearly, opaque) = (stroked(disc(254.0 / 255.0), width, location), stroked(disc(1.0), width, location));
            for (x, y) in (0..40).flat_map(|y| (0..60).map(move |x| (x, y))) {
                let (n, o) = (at(&nearly, x, y), at(&opaque, x, y));
                assert!(n.iter().zip(o).all(|(n, o)| (n - o).abs() <= 2), "{width} px {location} at ({x}, {y}): {n:?} vs {o:?}");
            }
        }
    }
}
