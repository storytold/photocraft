//! #33098: the fills of a move leave out the layer's transparent pixels where the selection lies
//! within the visible ones.

use super::*;

const BLUE: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0];

/// An empty layer with `area` blue and a black square at 40,40 (12 x 12), and the square, selected
/// with a 6 px margin, moved by 50,30.
fn moved(area: Option<[i32; 4]>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 140, "height": 120})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let blue = area.map(|a| (a, "#8080ff"));
    for ([x, y, w, h], color) in blue.into_iter().chain([([40, 40, 12, 12], "#000000")]) {
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("select.rect", json!({"x": 34, "y": 34, "width": 24, "height": 24})).unwrap();
    s.execute("paint.contentAwareMove", json!({"offset": [50, 30]})).unwrap();
    s
}

/// The 24 x 24 pixels at `x0`, `y0`, without the black square at their middle when `rim`.
fn pixels(s: &Session, x0: i32, y0: i32, rim: bool) -> Vec<[f32; 4]> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let square = |v: i32| (6..18).contains(&v);
    (0..24).flat_map(|y| (0..24).map(move |x| (x, y))).filter(|&(x, y)| !(rim && square(x) && square(y))).map(|(x, y)| surf.rgba(x0 + x, y0 + y)).collect()
}

fn is_blue(px: &[f32; 4]) -> bool {
    px.iter().zip(BLUE).all(|(a, b)| (a - b).abs() <= 2.0 / 255.0)
}

#[test]
fn the_fills_copy_visible_pixels_only() {
    // 10 px of blue around the selection to the left and top, then none to the left.
    for left in [24, 34] {
        let s = moved(Some([left, 24, 90, 75]));
        assert!(pixels(&s, 34, 34, false).iter().all(is_blue), "the hole, layer from x {left}");
        assert!(pixels(&s, 84, 64, true).iter().all(is_blue), "around the landed square, layer from x {left}");
    }
    // Half over the layer's edge, or nothing visible around the content: no opaque fill.
    assert!(pixels(&moved(Some([46, 24, 80, 75])), 34, 34, false).iter().any(|px| px[3] == 0.0));
    assert!(pixels(&moved(None), 34, 34, false).iter().all(|px| px[3] == 0.0));
}
