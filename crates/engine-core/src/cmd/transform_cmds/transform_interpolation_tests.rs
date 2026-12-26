//! #15898: Free Transform's six methods on `edit.transform`, and the default from General › Image Interpolation.

use super::*;
use crate::prefs::Interpolation as Pref;

/// The document the reference application was measured with: 400 × 300, a 200 × 150 pixel layer at (100, 75), grey 128
/// with a black line along the start of every 10 px cell.
fn lined() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Lines", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let grey = 128.0 / 255.0;
        surface.fill_rect(Rect::new(100, 75, 300, 225), &[grey, grey, grey, 1.0]);
        (100..300).step_by(10).for_each(|x| surface.fill_rect(Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]));
        (75..225).step_by(10).for_each(|y| surface.fill_rect(Rect::new(100, y, 300, y + 1), &[0.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s
}

/// The lined layer after `edit.transform` with `params`, `interpolation` added when given.
fn drawn(s: &mut Session, mut params: Value, interpolation: Option<&str>) -> Surface {
    if let Some(name) = interpolation {
        params["interpolation"] = json!(name);
    }
    s.execute("edit.transform", params).unwrap();
    let st = s.active().unwrap();
    let out = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    assert!(s.undo());
    out
}

/// The red level of (`x`, `y`) over white, 0–255.
fn over_white(s: &Surface, x: i32, y: i32) -> f32 {
    let p = s.pixel(x, y);
    (p[0] * p[3] + 1.0 - p[3]) * 255.0
}

#[test]
fn a_scale_with_no_method_follows_the_image_interpolation_preference() {
    let mut s = lined();
    for scale in [json!({"scaleX": 173, "scaleY": 173}), json!({"scaleX": 57, "scaleY": 57}), json!({"scaleX": 150, "scaleY": 70})] {
        s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Preferences::default().general.image_interpolation);
        let automatic = drawn(&mut s, scale.clone(), Some("bicubicAutomatic"));
        assert!(automatic != drawn(&mut s, scale.clone(), Some("bicubic")), "{scale}: the fixture tells the methods apart");
        assert!(drawn(&mut s, scale.clone(), None) == automatic, "{scale}: Bicubic Automatic out of the box");
        for (pref, name) in [
            (Pref::Nearest, "nearest"),
            (Pref::Bilinear, "bilinear"),
            (Pref::Bicubic, "bicubic"),
            (Pref::BicubicSmoother, "bicubicSmoother"),
            (Pref::BicubicSharper, "bicubicSharper"),
        ] {
            s.edit_prefs(|p| p.general.image_interpolation = pref);
            let named = drawn(&mut s, scale.clone(), Some(name));
            assert!(drawn(&mut s, scale.clone(), None) == named, "{scale}: the {name} preference");
            assert!(drawn(&mut s, scale.clone(), Some("bicubicAutomatic")) == automatic, "{scale}: a named method wins over {name}");
        }
    }
}

/// Pixel rows and a column read from the reference application's own renders, x or y 140 to 151.
#[test]
fn scales_draw_the_references_pixels() {
    let mut s = lined();
    let enlarged = [128, 128, 128, 128, 128, 131, 138, 99, 29, 33, 104, 138];
    let reduced = [255, 255, 255, 68, 149, 128, 128, 144, 75, 77, 144, 128];
    for (scale, method, row) in
        [(173, "bicubicSmoother", enlarged), (173, "bicubicAutomatic", enlarged), (57, "bicubicSharper", reduced), (57, "bicubicAutomatic", reduced)]
    {
        let out = drawn(&mut s, json!({"scaleX": scale, "scaleY": scale}), Some(method));
        for (x, want) in (140..).zip(row) {
            let got = over_white(&out, x, 150);
            assert!((got - want as f32).abs() <= 2.0, "{scale} % {method} at x {x}: {got}, the reference draws {want}");
        }
    }
    // One axis grows and the other shrinks: each has its own filter.
    let out = drawn(&mut s, json!({"scaleX": 150, "scaleY": 70}), Some("bicubicAutomatic"));
    let (row, column) = ([22, 54, 129, 135, 128, 128, 128, 128, 128, 128, 128, 128], [82, 141, 128, 128, 128, 146, 55, 82, 141, 128, 128, 128]);
    for (i, (across, down)) in (140..).zip(row.into_iter().zip(column)) {
        let (x, y) = (over_white(&out, i, 150), over_white(&out, 145, i));
        assert!((x - across as f32).abs() <= 2.0 && (y - down as f32).abs() <= 2.0, "at {i}: {x} and {y}, the reference draws {across} and {down}");
    }
}

#[test]
fn a_move_keeps_bicubics_sampling_and_a_flipped_reduction_its_opaque_edges() {
    let mut s = lined();
    for moved in [json!({"dx": 3, "dy": 4}), json!({"dx": 2.5, "dy": 0.25})] {
        let bicubic = drawn(&mut s, moved.clone(), Some("bicubic"));
        for variant in ["bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
            assert!(drawn(&mut s, moved.clone(), Some(variant)) == bicubic, "{moved} {variant}");
        }
    }
    let flipped = json!({"matrix": [-0.57, 0, 0, 0.57, 314, 64.5]});
    for variant in ["bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
        let out = drawn(&mut s, flipped.clone(), Some(variant));
        let b = out.content_bounds();
        assert_eq!(b, drawn(&mut s, flipped.clone(), Some("bicubic")).content_bounds(), "{variant}");
        let y = (b.y0 + b.y1) / 2;
        // Next to the edge the source is grey or a black line, never the empty outside bleeding in.
        for x in [b.x0, b.x1 - 1] {
            let p = out.pixel(x, y);
            assert!(p[3] > 0.99, "{variant} at {x}: {p:?}");
        }
        assert!((over_white(&out, b.x0, y) - 128.0).abs() < 30.0, "{variant}: the far edge is grey, not darkened");
    }
}

#[test]
fn a_smart_object_keeps_its_own_method_whatever_a_transform_names() {
    let mut s = lined();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.smartObjects.setInterpolation", json!({"interpolation": "nearest"})).unwrap();
    let method = |s: &Session| {
        let st = s.active().unwrap();
        match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
            LayerContent::Smart(sm) => sm.interpolation,
            other => panic!("a smart object, not {other:?}"),
        }
    };
    s.execute("edit.transform", json!({"scaleX": 60, "scaleY": 60})).unwrap();
    assert_eq!(method(&s), Some(Interp::Nearest), "no method named: the preference leaves the object's own");
    s.execute("edit.transform", json!({"scaleX": 90, "scaleY": 90, "interpolation": "bicubicSharper"})).unwrap();
    assert_eq!(method(&s), Some(Interp::Nearest), "a named method does not replace it");
}

/// The box commits a move as a rectangle and the quad it goes to, whose scale is a rounding error off 1.
#[test]
fn a_move_committed_from_the_box_keeps_its_size_and_bicubics_sampling() {
    let mut s = lined();
    s.edit("Narrow", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surface = Surface::new(surface.format());
        (0..49).for_each(|x| surface.fill_rect(Rect::new(100 + x, 75, 101 + x, 124), &[x as f32 / 49.0, 0.5, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    for by in [0.5, 0.3, 7.0] {
        let (x0, y0, x1, y1) = (100.0 + by, 75.0 + by, 149.0 + by, 124.0 + by);
        let moved = json!({"rect": [100, 75, 149, 124], "quad": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]});
        let bicubic = drawn(&mut s, moved.clone(), Some("bicubic"));
        for method in ["bicubicAutomatic", "bicubicSmoother", "bicubicSharper"] {
            assert!(drawn(&mut s, moved.clone(), Some(method)) == bicubic, "{method} by {by}");
        }
    }
}

/// Transform Again draws what the transform it repeats would draw, with or without a method named.
#[test]
fn transform_again_repeats_the_method_that_ran() {
    for method in [None, Some("nearest")] {
        let mut s = lined();
        let mut params = json!({"rect": [100, 75, 300, 225], "quad": [[27, 20], [373, 20], [373, 280], [27, 280]]});
        if let Some(name) = method {
            params["interpolation"] = json!(name);
        }
        let once = drawn(&mut s, params, None);
        s.execute("edit.transform.again", json!({})).unwrap();
        let st = s.active().unwrap();
        assert!(*st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap() == once, "{method:?}");
    }
}

/// Red beside half-transparent blue, beside nothing: colour counts in full from any pixel that has some, and a fully
/// transparent one takes none away. Read from the reference application's own renders, row 80 of the 400 × 200 document.
#[test]
fn scales_mix_partly_transparent_pixels_as_the_reference_does() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Blocks", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let blocks = [
            (100, 60, 20, 40, [1.0, 1.0, 1.0, 1.0]),
            (130, 60, 20, 40, [1.0, 1.0, 1.0, 1.0]),
            (150, 60, 20, 40, [1.0, 0.0, 0.0, 1.0]),
            (170, 60, 20, 40, [0.0, 0.0, 1.0, 128.0 / 255.0]),
            (190, 60, 10, 10, [0.0, 1.0, 0.0, 1.0]),
        ];
        blocks.iter().for_each(|(x, y, w, h, c)| surface.fill_rect(Rect::new(*x, *y, x + w, y + h), c));
        Ok(())
    })
    .unwrap();
    let enlarged = [(98, [255, 255, 255, 200]), (99, [255, 255, 255, 55]), (183, [200, 0, 55, 227]), (184, [55, 0, 200, 156])];
    let reduced = [(132, [255, 255, 255, 16]), (161, [239, 0, 16, 247]), (162, [16, 0, 239, 136])];
    let far = [(147, [255, 255, 255, 242]), (152, [242, 0, 13, 248]), (153, [13, 0, 242, 135]), (156, [0, 0, 255, 7])];
    for (sx, sy, method, pixels) in [(170, 170, "bicubicSmoother", &enlarged[..]), (60, 60, "bicubicSharper", &reduced), (15, 60, "bicubicSharper", &far)] {
        let out = drawn(&mut s, json!({"scaleX": sx, "scaleY": sy}), Some(method));
        for (x, want) in pixels {
            let got: Vec<f32> = out.pixel(*x, 80).iter().map(|v| v * 255.0).collect();
            assert!(got.iter().zip(want).all(|(g, w)| (g - *w as f32).abs() <= 2.0), "{sx} % x {sy} % at {x}: {got:?}, want {want:?}");
        }
    }
}
