//! #28955: a Free Transform that only moves puts pixels on whole pixels; the numbers are the reference application's.

use super::*;

const LAYER: Rect = Rect { x0: 100, y0: 75, x1: 300, y1: 225 };

/// A 400 × 300 document with an opaque 200 × 150 pixel layer at (100, 75), every pixel unlike its neighbours.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px: Vec<f32> = (0..200 * 150).flat_map(|i| [(i % 7) as f32 / 6.0, (i % 11) as f32 / 10.0, (i % 2) as f32, 1.0]).collect();
        surface.write_region(LAYER, &px);
        Ok(())
    })
    .unwrap();
    s
}

fn layer(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn shifted(r: Rect, x: i32, y: i32) -> Rect {
    Rect::new(r.x0 + x, r.y0 + y, r.x1 + x, r.y1 + y)
}

/// `now` is `before` moved by (`x`, `y`) with no value changed.
fn assert_shifted(now: &Surface, before: &Surface, (x, y): (i32, i32), what: &str) {
    let from = before.content_bounds();
    let to = shifted(from, x, y);
    assert_eq!(now.content_bounds(), to, "{what}");
    assert!(now.read_region(to).iter().zip(before.read_region(from)).all(|(a, b)| (a - b).abs() < 1e-5), "{what}: the pixels changed");
}

#[test]
fn a_plain_move_lands_on_whole_pixels_and_keeps_every_pixel() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        let before = layer(&s).surface().unwrap().clone();
        for interpolation in ["nearest", "bilinear", "bicubic", "bicubicAutomatic"] {
            for ((dx, dy), to) in [((10.4, 0.0), (10, 0)), ((10.5, 0.0), (11, 0)), ((-10.6, 3.3), (-11, 3))] {
                let quad = [[100.0, 75.0], [300.0, 75.0], [300.0, 225.0], [100.0, 225.0]].map(|[x, y]: [f64; 2]| [x + dx, y + dy]);
                // The command's own offset, and the box's corners as the window commits them.
                for params in [json!({"dx": dx, "dy": dy}), json!({"rect": [100, 75, 300, 225], "quad": quad})] {
                    let mut p = params.clone();
                    p["interpolation"] = json!(interpolation);
                    s.execute("edit.transform", p).unwrap();
                    assert_shifted(layer(&s).surface().unwrap(), &before, to, &format!("{depth} bit {interpolation} {params}"));
                    assert!(s.undo());
                }
            }
        }
    }
}

#[test]
fn masks_and_the_selection_move_with_the_pixels() {
    let mut s = session(16);
    s.execute("select.rect", json!({"x": 140, "y": 90, "width": 80, "height": 90})).unwrap();
    s.execute("edit.transform", json!({"dx": 0.5, "dy": 100.5})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    let landed = Rect::new(141, 191, 221, 281);
    assert_eq!(selection.content_bounds(), landed);
    assert!(selection.read_region(landed).iter().all(|v| *v == 1.0), "the outline stays hard");
    assert_eq!(layer(&s).surface().unwrap().sample_channel(150, 280, 3), 1.0, "the last row moved whole");

    let mut s = session(16);
    s.execute("select.rect", json!({"x": 140, "y": 90, "width": 80, "height": 90})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    let mask = |s: &Session| layer(s).mask.as_ref().unwrap().surface.clone();
    let before = mask(&s);
    s.execute("edit.transform", json!({"dx": 10.5})).unwrap();
    assert_shifted(&mask(&s), &before, (11, 0), "a linked mask");
}

#[test]
fn a_scale_or_turn_and_a_smart_object_keep_the_fraction() {
    let at = |x: f64| json!({"scaleX": 91.3, "scaleY": 87.1, "dx": x, "interpolation": "bilinear"});
    let turned = |x: f64| json!({"rotate": 10, "dx": x, "interpolation": "bilinear"});
    let inside = Rect::new(150, 110, 250, 190);
    let drawn = |p: Value| {
        let mut s = session(16);
        s.execute("edit.transform", p).unwrap();
        layer(&s).surface().unwrap().read_region(inside)
    };
    assert!(drawn(at(0.37)) != drawn(at(0.0)), "a scale");
    assert!(drawn(turned(0.37)) != drawn(turned(0.0)), "a turn");

    let mut s = session(16);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let x = |s: &Session| match &layer(s).content {
        LayerContent::Smart(sm) => sm.transform.m[4],
        other => panic!("a smart object, not {other:?}"),
    };
    let before = x(&s);
    s.execute("edit.transform", json!({"dx": 0.37})).unwrap();
    assert!((x(&s) - before - 0.37).abs() < 1e-6);
}

/// Pixels moved together with a layer that keeps the fraction keep it too, so repeated moves don't part them.
#[test]
fn pixels_moved_with_a_smart_object_stay_beside_it() {
    for grouped in [false, true] {
        let mut s = session(16);
        let pixels = layer(&s).id;
        s.execute("layer.new.layerViaCopy", json!({})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let smart = layer(&s).id;
        let both = json!([pixels.0, smart.0]);
        if grouped {
            s.execute("layer.select", json!({"layer": pixels.0, "mode": "add"})).unwrap();
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        let moved = if grouped { json!([layer(&s).id.0]) } else { both };
        for _ in 0..2 {
            s.execute("edit.transform", json!({"layers": moved, "dx": 0.4, "interpolation": "bilinear"})).unwrap();
        }
        let doc = &s.active().unwrap().doc;
        let surface = doc.layer(pixels).unwrap().surface().unwrap();
        // Each move by 0.4 px leaves the edge column 0.6 of its alpha; a jump to a whole pixel leaves none or all.
        let edge = surface.sample_channel(100, 150, 3);
        assert!((edge - 0.36).abs() < 0.01, "grouped {grouped}: the pixels moved by the fraction, not to alpha {edge}");
        let LayerContent::Smart(sm) = &doc.layer(smart).unwrap().content else { panic!("a smart object") };
        assert!((sm.transform.m[4].fract() - 0.8).abs() < 1e-6, "grouped {grouped}: {:?}", sm.transform);
    }
}

#[test]
fn a_move_that_rounds_to_none_leaves_the_background() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let before = layer(&s).clone();
    let background = |s: &Session| s.active().unwrap().doc.is_background(before.id);
    s.execute("edit.transform", json!({"dx": 0.3, "dy": -0.4})).unwrap();
    assert!(background(&s));
    assert_eq!((&layer(&s).name, layer(&s).locks), (&before.name, before.locks));
    s.execute("edit.transform", json!({"dx": 0.5})).unwrap();
    assert!(!background(&s), "a move of a whole pixel makes it a normal layer");

    assert!(s.undo());
    s.edit("Lock All", |doc, _| {
        doc.layer_mut(before.id).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    assert!(s.execute("edit.transform", json!({"dx": 0.3})).is_err());
}
