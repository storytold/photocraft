//! #33098: the fills of a move leave out the layer's transparent pixels where the selection lies
//! within the visible ones.

use super::*;

/// An empty layer, blue in `area`, with a black square at 27,27 (4 x 4), and the square, selected
/// with a 13 px margin, moved by 54,38. The canvas is small because a fill samples all of it.
fn moved([x, y, w, h]: [i32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for ([x, y, w, h], color) in [([x, y, w, h], "#8080ff"), ([27, 27, 4, 4], "#000000")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("select.rect", json!({"x": 14, "y": 14, "width": 30, "height": 30})).unwrap();
    s.execute("paint.contentAwareMove", json!({"offset": [54, 38]})).unwrap();
    s
}

/// The 30 x 30 pixels at `x0`, `y0`, without the black square at their middle when `landed`.
fn pixels(s: &Session, x0: i32, y0: i32, landed: bool) -> Vec<[f32; 4]> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let square = |v: i32| (13..17).contains(&v);
    let all = (0..30).flat_map(|y| (0..30).map(move |x| (x, y)));
    all.filter(|&(x, y)| !(landed && square(x) && square(y))).map(|(x, y)| surf.rgba(x0 + x, y0 + y)).collect()
}

/// Opaque blue, up to `levels` of 255 off.
fn blue(px: &[[f32; 4]], levels: f32) -> bool {
    px.iter().all(|p| p.iter().zip([128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0]).all(|(a, b)| (a - b).abs() <= levels / 255.0))
}

#[test]
fn the_fills_copy_visible_pixels_only() {
    // 10 px of layer around the selection and the landing place.
    let s = moved([4, 4, 104, 88]);
    assert!(blue(&pixels(&s, 14, 14, false), 2.0), "the hole");
    assert!(blue(&pixels(&s, 68, 52, true), 2.0), "around the landed square");
    // The layer ends with the selection's left side: opaque all the same.
    assert!(blue(&pixels(&moved([14, 4, 94, 88]), 14, 14, false), 12.0), "the hole at the layer's side");
    // Half over the layer's edge: no opaque fill.
    assert!(pixels(&moved([29, 4, 79, 88]), 14, 14, false).iter().any(|px| px[3] == 0.0));
}
