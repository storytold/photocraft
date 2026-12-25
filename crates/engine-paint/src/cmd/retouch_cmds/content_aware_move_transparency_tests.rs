//! #33098: the fills of a move leave out the layer's transparent pixels where the selection lies
//! within the visible ones.

use super::*;

/// An empty layer with `area` blue and a black square at 40,40 (8 x 8), and the square, selected with
/// a 16 px margin, moved by 70,40.
fn moved(area: Option<[i32; 4]>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 170, "height": 140})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let blue = area.map(|a| (a, "#8080ff"));
    for ([x, y, w, h], color) in blue.into_iter().chain([([40, 40, 8, 8], "#000000")]) {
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

fn is_blue(px: &[f32; 4]) -> bool {
    px.iter().zip([128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0]).all(|(a, b)| (a - b).abs() <= 2.0 / 255.0)
}

#[test]
fn the_fills_copy_visible_pixels_only() {
    // The layer reaches 10 px past the selection and the landing place, then ends with the selection's
    // left side.
    for [x, y, w, h] in [[14, 14, 130, 100], [24, 14, 120, 100]] {
        let s = moved(Some([x, y, w, h]));
        assert!(pixels(&s, 24, 24, false).iter().all(is_blue), "the hole, layer from {x}");
        assert!(pixels(&s, 94, 64, true).iter().all(is_blue), "around the landed square, layer from {x}");
    }
    // Half over the layer's edge, or nothing visible around the content: no opaque fill.
    assert!(pixels(&moved(Some([44, 14, 100, 100])), 24, 24, false).iter().any(|px| px[3] == 0.0));
    assert!(pixels(&moved(None), 24, 24, false).iter().all(|px| px[3] == 0.0));
}
