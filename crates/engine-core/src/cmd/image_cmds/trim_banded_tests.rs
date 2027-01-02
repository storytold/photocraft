//! Banded/tiled edge scanning for `image.trim` (#35277): equivalence with whole-canvas flattening
//! across chunk/band/strip boundaries and gigapixel-scale (> `MAX_RENDER_PIXELS`) support.

use photocraft_color::SampleType;
use photocraft_doc::{Document, Effect};
use photocraft_geom::Rect;
use serde_json::json;

use super::trim_background_tests::paint;
use super::{TrimScanLayout, find_trim_bounds, flatten_whole};

/// Reference whole-canvas bounds computed via `flatten_whole`, matching the original algorithm.
fn reference_trim_rect(doc: &Document, based_on: Option<&str>, sides: [bool; 4]) -> Option<Rect> {
    let canvas = doc.bounds();
    let buf = flatten_whole(doc, "image.trim").unwrap();
    let w = canvas.width() as usize;
    let reference = match based_on {
        Some("topLeft") => buf.px.first().copied(),
        Some("bottomRight") => buf.px.last().copied(),
        _ => None,
    };
    let half_step = match doc.depth {
        SampleType::U8 => Some(0.5 / 255.0),
        SampleType::U16 => Some(0.5 / 65535.0),
        SampleType::F32 => None,
    };
    let differs = |q: [f32; 4]| match reference {
        None => half_step.map_or(q[3] > 0.0, |h| q[3] >= h),
        Some(r) => (0..4).any(|c| (q[c] * q[3] - r[c] * r[3]).abs() > 0.5 / 255.0 || (c == 3 && (q[3] - r[3]).abs() > 0.5 / 255.0)),
    };
    let mut b = Rect::EMPTY;
    for (i, q) in buf.px.iter().enumerate() {
        if differs(*q) {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            b = if b.is_empty() { Rect::new(x, y, x + 1, y + 1) } else { b.union(&Rect::new(x, y, x + 1, y + 1)) };
        }
    }
    if b.is_empty() {
        return None;
    }
    let [left, top, right, bottom] = sides;
    Some(Rect::new(
        if left { b.x0 } else { canvas.x0 },
        if top { b.y0 } else { canvas.y0 },
        if right { b.x1 } else { canvas.x1 },
        if bottom { b.y1 } else { canvas.y1 },
    ))
}

fn apply_sides(canvas: Rect, found: Rect, sides: [bool; 4]) -> Option<Rect> {
    if found.is_empty() {
        return None;
    }
    let [left, top, right, bottom] = sides;
    Some(Rect::new(
        if left { found.x0 } else { canvas.x0 },
        if top { found.y0 } else { canvas.y0 },
        if right { found.x1 } else { canvas.x1 },
        if bottom { found.y1 } else { canvas.y1 },
    ))
}

fn assert_matches_flatten_whole(doc: &Document, label: &str) {
    let canvas = doc.bounds();
    // Tiny chunks, bands and strips force multiple horizontal chunks, vertical bands and edge strips.
    let small_layout = TrimScanLayout { chunk_w: 7, band_h: 5, strip_w: 3, band_rows: 5 };
    for based_on in [None, Some("topLeft"), Some("bottomRight")] {
        for mask in 1u8..16 {
            let sides = [(mask & 1) != 0, (mask & 2) != 0, (mask & 4) != 0, (mask & 8) != 0];
            let expected = reference_trim_rect(doc, based_on, sides);
            for shortcut in [false, true] {
                let got_found = find_trim_bounds(doc, based_on, sides, small_layout, shortcut).unwrap();
                let got = apply_sides(canvas, got_found, sides);
                assert_eq!(got, expected, "{label} basedOn={based_on:?} sides={sides:?} shortcut={shortcut}");
            }
        }
    }
}

#[test]
fn banded_trim_matches_flatten_whole_across_modes_sides_and_geometries() {
    // 1. Interior off-tile painted patches on transparent canvas.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 31, "height": 23, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(4, 3, 12, 9), [1.0, 0.0, 0.0, 1.0]);
    paint(&mut s, Rect::new(19, 14, 26, 20), [0.0, 0.5, 1.0, 0.8]);
    assert_matches_flatten_whole(&s.active().unwrap().doc, "interior transparent");

    // 2. White Background with a corner-touching rect (so canvas \ U differs from topLeft).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 29, "height": 19, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, Rect::new(0, 0, 9, 7), [1.0, 0.0, 0.0, 1.0]);
    assert_matches_flatten_whole(&s.active().unwrap().doc, "topLeft corner patch");

    // 3. Full top-edge red stripe on white Background (exercises partial outside + inside scan).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 25, "height": 21, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, Rect::new(0, 0, 25, 6), [1.0, 0.0, 0.0, 1.0]);
    assert_matches_flatten_whole(&s.active().unwrap().doc, "top stripe matching topLeft");

    // 4. Full top-edge red stripe with an interior differing pixel inside the stripe.
    paint(&mut s, Rect::new(11, 2, 13, 4), [0.0, 1.0, 0.0, 1.0]);
    assert_matches_flatten_whole(&s.active().unwrap().doc, "top stripe with interior accent");

    // 5. All-matching no-op (empty transparent & uniform white).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 17, "height": 13, "background": "transparent"})).unwrap();
    assert_matches_flatten_whole(&s.active().unwrap().doc, "empty transparent");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 17, "height": 13, "background": "white"})).unwrap();
    assert_matches_flatten_whole(&s.active().unwrap().doc, "uniform white");

    // 6. Layer with Drop Shadow effect (spatial halo disables uniform shortcut and extends bounds).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 35, "height": 27, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(10, 8, 18, 14), [0.2, 0.4, 0.9, 1.0]);
    s.edit("Add Drop Shadow", |doc, _| {
        doc.layers[0].effects.items.push(Effect::default_drop_shadow());
        Ok(())
    })
    .unwrap();
    assert_matches_flatten_whole(&s.active().unwrap().doc, "layer with drop shadow");
}

#[test]
fn trim_succeeds_on_gigapixel_canvas_past_max_render_pixels() {
    // 40,000 x 30,000 = 1,200,000,000 px > MAX_RENDER_PIXELS (1,073,741,824).
    const { assert!(40_000u64 * 30_000u64 > photocraft_compose::MAX_RENDER_PIXELS) };

    // Transparent background: trims to exact painted rect.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(12345, 23456, 12545, 23576), [1.0, 0.0, 0.0, 1.0]);
    let res = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    assert_eq!(res, json!({"x": 12345, "y": 23456, "width": 200, "height": 120}));
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (200, 120));

    // White Background + painted rect on Layer 1: trims by topLeft and bottomRight.
    for based_on in ["topLeft", "bottomRight"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        paint(&mut s, Rect::new(20000, 10000, 20300, 10150), [0.0, 0.0, 1.0, 1.0]);
        let res = s.execute("image.trim", json!({"basedOn": based_on})).unwrap();
        assert_eq!(res, json!({"x": 20000, "y": 10000, "width": 300, "height": 150}), "{based_on}");
        let doc = &s.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height), (300, 150), "{based_on}");
    }

    // Partial side selection on gigapixel canvas: trim only top and left.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    paint(&mut s, Rect::new(500, 700, 600, 800), [0.0, 1.0, 0.0, 1.0]);
    let res = s.execute("image.trim", json!({"basedOn": "transparent", "top": true, "left": true, "bottom": false, "right": false})).unwrap();
    assert_eq!(res, json!({"x": 500, "y": 700, "width": 39500, "height": 29300}));
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (39500, 29300));
}
