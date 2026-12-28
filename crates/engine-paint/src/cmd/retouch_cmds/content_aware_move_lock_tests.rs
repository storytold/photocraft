//! #33323: a move on a layer with locked transparent pixels keeps the layer's colours.

use super::*;

/// Moved away, the object leaves a place filled with empty pixels only; moved a little, it lands
/// partly on its old place, and the fills mix its pixels with empty ones. The canvas is small because
/// a fill samples all of it.
#[test]
fn a_locked_layer_keeps_the_colour_of_a_lone_object() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 56, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 14, "y": 14, "width": 16, "height": 16})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    s.execute("select.rect", json!({"x": 9, "y": 9, "width": 26, "height": 26})).unwrap();
    for offset in [[24, 20], [12, 6]] {
        s.execute("paint.contentAwareMove", json!({"offset": offset})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        for (x, y) in (0..48).flat_map(|y| (0..56).map(move |x| (x, y))) {
            let px = surf.rgba(x, y);
            if (14..30).contains(&x) && (14..30).contains(&y) {
                assert_eq!(px, [1.0, 0.0, 0.0, 1.0], "{offset:?}: the object at {x},{y}");
            } else {
                assert_eq!(px[3], 0.0, "{offset:?}: empty at {x},{y}");
            }
        }
        s.execute("edit.undo", json!({})).unwrap();
    }
}
