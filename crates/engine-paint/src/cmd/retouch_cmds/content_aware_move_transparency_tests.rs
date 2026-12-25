//! #33098: the fills of a move leave out the layer's transparent pixels where the selection lies
//! within the visible ones.

use super::*;

/// An empty layer, blue in `area`, with a black square at 40,40 (8 x 8), and the square, selected
/// with a 16 px margin, moved by 70,40. A move takes about a second, as a fill samples all of the
/// canvas; on a smaller one the landing place comes out right even without the fix.
fn moved([x, y, w, h]: [i32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 170, "height": 140})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for ([x, y, w, h], color) in [([x, y, w, h], "#8080ff"), ([40, 40, 8, 8], "#000000")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("select.rect", json!({"x": 24, "y": 24, "width": 40, "height": 40})).unwrap();
    s.execute("paint.contentAwareMove", json!({"offset": [70, 40]})).unwrap();
    s
}

/// The 40 x 40 pixels at `x0`, `y0`, without the black square at their middle when `landed`.
fn pixels(s: &Session, x0: i32, y0: i32, landed: bool) -> Vec<[f32; 4]> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let square = |v: i32| (16..24).contains(&v);
    let all = (0..40).flat_map(|y| (0..40).map(move |x| (x, y)));
    all.filter(|&(x, y)| !(landed && square(x) && square(y))).map(|(x, y)| surf.rgba(x0 + x, y0 + y)).collect()
}

/// Opaque blue, up to `levels` of 255 off.
fn blue(px: &[[f32; 4]], levels: f32) -> bool {
    px.iter().all(|p| p.iter().zip([128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0]).all(|(a, b)| (a - b).abs() <= levels / 255.0))
}

#[test]
fn the_fills_copy_visible_pixels_only() {
    // 10 px of layer around the selection and the landing place.
    let s = moved([14, 14, 130, 100]);
    assert!(blue(&pixels(&s, 24, 24, false), 2.0), "the hole");
    assert!(blue(&pixels(&s, 94, 64, true), 2.0), "around the landed square");
    // The layer ends with the selection's left side: opaque all the same.
    assert!(blue(&pixels(&moved([24, 14, 120, 100]), 24, 24, false), 12.0), "the hole at the layer's side");
    // Half over the layer's edge: no opaque fill.
    assert!(pixels(&moved([44, 14, 100, 100]), 24, 24, false).iter().any(|px| px[3] == 0.0));
}
