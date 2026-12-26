//! Picture Frame with a rectangular selection is laid out inside the selection's bounds, so its
//! four sides land inside them. Before, it was laid out on the whole canvas and then cut by the
//! selection, which left nothing visible for a selection like this one.

use super::*;

#[test]
fn picture_frame_fits_selection_bounds() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 150})).unwrap();

    let r = s.execute("filter.render.pictureFrame", json!({"frame": "doubleLine"})).unwrap();
    let b: Vec<i64> = r["bounds"]
        .as_array()
        .expect("the frame draws inside the selection")
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    let (x0, y0, x1, y1) = (b[0], b[1], b[2], b[3]);

    // Everything drawn lies inside the selection (100..300, 50..200)...
    assert!(x0 >= 100 && y0 >= 50 && x1 <= 300 && y1 <= 200, "{b:?}");
    // ...and the frame spans most of it on both axes, rather than a cut-off corner.
    assert!(x1 - x0 > 200 / 2 && y1 - y0 > 150 / 2, "{b:?}");
}
