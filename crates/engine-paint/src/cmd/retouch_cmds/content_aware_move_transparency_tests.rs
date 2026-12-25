//! #33098: the fills of a move leave out the layer's transparent pixels where visible pixels surround
//! the selection.

use super::*;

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

fn hole(s: &Session) -> Vec<[f32; 4]> {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    (34..58).flat_map(|y| (34..58).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect()
}

#[test]
fn the_hole_is_filled_from_the_visible_pixels_only() {
    // 10 px of blue around the selection to the left and top, more to the right and bottom.
    for px in hole(&moved(Some([24, 24, 90, 75]))) {
        let want = [128.0 / 255.0, 128.0 / 255.0, 1.0, 1.0];
        assert!(px.iter().zip(want).all(|(a, b)| (a - b).abs() <= 2.0 / 255.0), "{px:?}");
    }
    // Nothing visible around the content: nothing to fill the hole with.
    assert!(hole(&moved(None)).iter().all(|px| px[3] == 0.0));
}
