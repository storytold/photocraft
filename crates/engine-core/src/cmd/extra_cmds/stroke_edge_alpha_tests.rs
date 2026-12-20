//! #26654: Edit › Stroke with no selection weights the band by the layer's own alpha, as the
//! reference application does: a 50 % edge gets a 50 % stroke. Fully opaque layers and strokes of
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

/// The sliding maximum the weights come from equals a brute-force square window.
#[test]
fn the_weights_window_matches_a_brute_force_maximum() {
    let (w, h) = (23, 17);
    let m: Vec<f32> = (0..w * h).map(|i| ((i * 37 + 11) % 101) as f32 / 100.0).collect();
    for r in [0, 1, 2, 5, 30] {
        let got = super::max_within(&m, w, h, r);
        for y in 0..h {
            for x in 0..w {
                let mut want = 0.0f32;
                for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                    for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                        want = want.max(m[yy * w + xx]);
                    }
                }
                assert_eq!(got[y * w + x], want, "r {r} at ({x}, {y})");
            }
        }
    }
}

/// Inside and Outside were not measured on a partly transparent edge: they keep today's
/// full-strength band.
#[test]
fn inside_and_outside_keep_todays_band_on_a_partly_transparent_edge() {
    for (location, x) in [("outside", 8), ("inside", 12)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let half = photocraft_raster::from_rgba(&surf.format(), [0.0, 128.0 / 255.0, 1.0, 0.5]);
            surf.fill_rect(photocraft_geom::Rect::new(10, 10, 40, 30), &half);
            Ok(())
        })
        .unwrap();
        s.execute("edit.stroke", json!({"width": 4, "location": location, "color": "#c81e1e"})).unwrap();
        // x 8 is in the Outside band, x 12 in the Inside one.
        assert_eq!(at(&s, x, 20), [200, 30, 30, 255], "{location}: full strength at ({x}, 20)");
    }
}

/// A soft edge (alpha falling off over several pixels, as a soft brush or a blur leaves it) was
/// not measured: it keeps today's stroke. Only an edge whose layer pixels within the band's reach
/// share one partial alpha is weighted.
#[test]
fn a_soft_edge_keeps_todays_stroke() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.fill_rect(photocraft_geom::Rect::new(20, 0, 60, 40), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        // A ramp from 1/8 to 7/8 alpha over x 13..20.
        for x in 13..20 {
            let a = (x - 12) as f32 / 8.0;
            surf.fill_rect(photocraft_geom::Rect::new(x, 0, x + 1, 40), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, a]));
        }
        Ok(())
    })
    .unwrap();
    stroke(&mut s);
    // x 13..=19 as Stroke gave them before #26654.
    let want = [[226, 16, 16, 60], [200, 30, 30, 255], [200, 30, 30, 255], [200, 30, 30, 255], [200, 30, 30, 255], [238, 9, 9, 207], [247, 4, 4, 227]];
    let got: Vec<_> = (13..20).map(|x| at(&s, x, 20)).collect();
    assert_eq!(got, want);
}
