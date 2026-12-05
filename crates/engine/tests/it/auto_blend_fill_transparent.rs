//! #14211: Auto-Blend Layers' Fill Transparent Areas (`contentAwareFill`) adds a merged layer
//! on top of the blended layers and fills the pixels the blend leaves empty.

use photocraft_doc::{Layer, LayerId};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::json;

const W: i32 = 400;
const H: i32 = 300;

/// A textured scene (blocks on grey), `dy` px lower, written over x `x0..x1`.
fn paint(s: &mut Session, id: LayerId, x0: i32, x1: i32, dy: i32) {
    s.edit("scene", |doc, _| {
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        for y in dy..H {
            for x in x0..x1 {
                let (sx, sy) = (x, y - dy);
                let c = if (sx / 40 + sy / 40) % 2 == 0 { [0.8, 0.3, 0.2] } else { [0.3, 0.6, 0.8] };
                let g = if (sx * 7 + sy * 13) % 5 == 0 { 0.03 } else { 0.0 };
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[c[0] + g, c[1] + g, c[2] + g, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
}

/// "Left" (x 0..240) and "Right" (x 160..400), both selected. `drop` shifts Right down, so the
/// top strip of its columns holds nothing on any layer.
fn pair(drop: i32) -> (Session, LayerId, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H, "depth": 8, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Left"})).unwrap();
    let left = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, left, 0, 240, 0);
    s.execute("layer.new.layer", json!({"name": "Right"})).unwrap();
    let right = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, right, 160, W, drop);
    s.execute("layer.select", json!({"layers": [left.0, right.0]})).unwrap();
    (s, left, right)
}

fn labels(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

fn alpha_at(s: &Session, id: LayerId, x: i32, y: i32) -> f32 {
    let st = s.active().unwrap();
    let surf = st.doc.layer(id).and_then(Layer::surface).unwrap();
    let fmt = surf.format();
    photocraft_raster::to_rgba(&fmt, &surf.pixel(x, y))[3]
}

fn merged_id(s: &Session, name: &str) -> LayerId {
    s.active().unwrap().doc.layers.iter().find(|l| l.name == name).map(|l| l.id).unwrap_or_else(|| panic!("no layer {name}"))
}

#[test]
fn transparent_pixels_are_filled_into_a_merged_layer() {
    let (mut s, left, right) = pair(20);
    assert!(alpha_at(&s, right, 300, 10) <= 0.0 && alpha_at(&s, left, 300, 10) <= 0.0);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let tail: Vec<String> = labels(&s).into_iter().rev().take(5).rev().collect();
    assert_eq!(tail, ["Auto-Blend Layers", "Stamp Layers", "Trim", "Load Selection", "Fill"]);
    let merged = merged_id(&s, "Right (merged)");
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [merged], "the merged layer is the only selected layer");
    assert!(st.doc.layer(merged).unwrap().mask.is_none());
    assert_eq!((st.doc.size.width, st.doc.size.height), (W as _, H as _), "the canvas never changes");
    assert!(alpha_at(&s, merged, 300, 10) >= 1.0, "the empty strip is filled");
    for (x, y) in [(0, 0), (399, 0), (200, 150), (399, 299), (250, 5)] {
        assert!(alpha_at(&s, merged, x, y) >= 1.0, "({x}, {y}) is opaque");
    }
    // Each state is its own undo step.
    s.undo();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Load Selection"));
    assert!(alpha_at(&s, merged, 300, 10) <= 0.0, "undoing the Fill leaves the strip empty");
}

#[test]
fn without_transparent_pixels_only_the_stamp_and_trim_are_added() {
    let (mut s, ..) = pair(0);
    let before = labels(&s).len();
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let all = labels(&s);
    assert_eq!(all[before..], ["Auto-Blend Layers", "Stamp Layers", "Trim"]);
    let merged = merged_id(&s, "Right (merged)");
    assert!(alpha_at(&s, merged, 200, 150) >= 1.0);
}

#[test]
fn off_adds_no_merged_layer_and_leaves_pixels_transparent() {
    for params in [json!({"method": "panorama", "seamlessTones": false}), json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": false})] {
        let (mut s, left, right) = pair(20);
        let layers = s.active().unwrap().doc.layers.iter().count();
        s.execute("edit.autoBlendLayers", params).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.layers.iter().count(), layers, "no merged layer");
        assert_eq!(labels(&s).last().map(String::as_str), Some("Auto-Blend Layers"));
        assert!(alpha_at(&s, left, 300, 10) <= 0.0 && alpha_at(&s, right, 300, 10) <= 0.0);
    }
}

#[test]
fn a_wrong_type_is_an_error_and_changes_nothing() {
    let (mut s, ..) = pair(20);
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for bad in [json!("yes"), json!(1), json!([true])] {
        s.execute("edit.autoBlendLayers", json!({"method": "panorama", "contentAwareFill": bad})).unwrap_err();
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
