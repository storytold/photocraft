//! #14211: Auto-Blend Layers' Fill Transparent Areas (`contentAwareFill`) adds a merged layer
//! on top of the blended layers and fills the pixels the blend leaves empty.

use photocraft_doc::{Layer, LayerId};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::json;

const W: i32 = 120;
const H: i32 = 90;

/// A textured scene (blocks on grey) on a canvas `h` high, `dy` px lower, written over x `x0..x1`.
fn paint(s: &mut Session, id: LayerId, x0: i32, x1: i32, dy: i32, h: i32) {
    s.edit("scene", |doc, _| {
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        for y in dy..h {
            for x in x0..x1 {
                let (sx, sy) = (x, y - dy);
                let c = if (sx / 12 + sy / 12) % 2 == 0 { [0.8, 0.3, 0.2] } else { [0.3, 0.6, 0.8] };
                let g = if (sx * 7 + sy * 13) % 5 == 0 { 0.03 } else { 0.0 };
                surf.fill_rect(Rect::new(x, y, x + 1, y + 1), &[c[0] + g, c[1] + g, c[2] + g, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
}

/// "Left" (x 0..72) and "Right" (x 48..120), both selected. `drop` shifts Right down, so the
/// top strip of its columns holds nothing on any layer.
fn pair(drop: i32) -> (Session, LayerId, LayerId) {
    sized_pair(W, H, 72, 48, drop)
}

/// Like `pair` on a `w` x `h` canvas: "Left" is x `0..left_end`, "Right" is x `right_start..w`.
fn sized_pair(w: i32, h: i32, left_end: i32, right_start: i32, drop: i32) -> (Session, LayerId, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Left"})).unwrap();
    let left = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, left, 0, left_end, 0, h);
    s.execute("layer.new.layer", json!({"name": "Right"})).unwrap();
    let right = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, right, right_start, w, drop, h);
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
    let (mut s, left, right) = pair(6);
    assert!(alpha_at(&s, right, 90, 3) <= 0.0 && alpha_at(&s, left, 90, 3) <= 0.0);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let tail: Vec<String> = labels(&s).into_iter().rev().take(5).rev().collect();
    assert_eq!(tail, ["Auto-Blend Layers", "Stamp Layers", "Trim", "Load Selection", "Fill"]);
    let merged = merged_id(&s, "Right (merged)");
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [merged], "the merged layer is the only selected layer");
    assert!(st.doc.layer(merged).unwrap().mask.is_none());
    assert_eq!((st.doc.size.width, st.doc.size.height), (W as _, H as _), "the canvas never changes");
    assert!(alpha_at(&s, merged, 90, 3) >= 1.0, "the empty strip is filled");
    for (x, y) in [(0, 0), (W - 1, 0), (60, 45), (W - 1, H - 1), (75, 2)] {
        assert!(alpha_at(&s, merged, x, y) >= 1.0, "({x}, {y}) is opaque");
    }
    // Each state is its own undo step.
    s.undo();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Load Selection"));
    assert!(alpha_at(&s, merged, 90, 3) <= 0.0, "undoing the Fill leaves the strip empty");
}

/// The canvas is wider than one raster tile (256 px), so the empty strip of the Right layer reaches
/// into the second tile column.
#[test]
fn transparent_pixels_in_a_later_tile_are_filled() {
    const TILE_W: i32 = 300;
    const TILE_H: i32 = 24;
    let (mut s, left, right) = sized_pair(TILE_W, TILE_H, 180, 120, 6);
    assert!(alpha_at(&s, right, 290, 3) <= 0.0 && alpha_at(&s, left, 290, 3) <= 0.0);
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let merged = merged_id(&s, "Right (merged)");
    for (x, y) in [(290, 3), (TILE_W - 1, 0), (256, 0), (255, 0)] {
        assert!(alpha_at(&s, merged, x, y) >= 1.0, "({x}, {y}) is opaque");
    }
}

#[test]
fn without_transparent_pixels_only_the_stamp_and_trim_are_added() {
    let (mut s, ..) = pair(0);
    let before = labels(&s).len();
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let all = labels(&s);
    assert_eq!(all[before..], ["Auto-Blend Layers", "Stamp Layers", "Trim"]);
    let merged = merged_id(&s, "Right (merged)");
    assert!(alpha_at(&s, merged, 60, 45) >= 1.0);
}

#[test]
fn off_adds_no_merged_layer_and_leaves_pixels_transparent() {
    for params in [json!({"method": "panorama", "seamlessTones": false}), json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": false})] {
        let (mut s, left, right) = pair(6);
        let layers = s.active().unwrap().doc.layers.iter().count();
        s.execute("edit.autoBlendLayers", params).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.layers.iter().count(), layers, "no merged layer");
        assert_eq!(labels(&s).last().map(String::as_str), Some("Auto-Blend Layers"));
        assert!(alpha_at(&s, left, 90, 3) <= 0.0 && alpha_at(&s, right, 90, 3) <= 0.0);
    }
}

#[test]
fn a_wrong_type_is_an_error_and_changes_nothing() {
    let (mut s, ..) = pair(6);
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for bad in [json!("yes"), json!(1), json!([true])] {
        s.execute("edit.autoBlendLayers", json!({"method": "panorama", "contentAwareFill": bad})).unwrap_err();
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

/// Two layers whose alpha is just under 1 (it rounds to fully opaque in the 8-bit selection).
fn nearly_opaque_pair() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": 32, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for (name, x0, x1) in [("Left", 0, 40), ("Right", 24, 64)] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("scene", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(x0, 0, x1, 48), &[0.5, 0.4, 0.3, 0.9999]);
            Ok(())
        })
        .unwrap();
        ids.push(id.0);
    }
    s.execute("layer.select", json!({"layers": ids})).unwrap();
    s
}

#[test]
fn alpha_that_rounds_to_opaque_adds_no_selection_and_no_error() {
    let mut s = nearly_opaque_pair();
    let before = labels(&s).len();
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    assert_eq!(labels(&s)[before..], ["Auto-Blend Layers", "Stamp Layers", "Trim"]);
}

#[test]
fn the_fill_state_is_named_when_history_is_full() {
    let (mut s, ..) = pair(6);
    let st = s.active_mut().unwrap();
    st.history.max_states = st.history.past_len();
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    assert_eq!(labels(&s).last().map(String::as_str), Some("Fill"));
}

/// #21279: a failed fill step leaves nothing of the command behind: the blend's masks, its
/// History state and the stamped layer are taken back with it.
#[test]
fn a_failed_fill_takes_the_blend_back_too() {
    // The layers sit in a group with its pixels locked: the stamp of the blend lands there, and the
    // Content-Aware Fill refuses it.
    let (mut s, left, right) = pair(6);
    let group = s.execute("layer.groupLayers", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layers": [group]})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("layer.select", json!({"layers": [left.0, right.0]})).unwrap();
    let (doc, steps, labels_before) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len(), labels(&s));
    s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap_err();
    let st = s.active().unwrap();
    assert!(*st.doc == *doc, "the document is as it was");
    assert_eq!(st.history.past_len(), steps, "no History state is left");
    assert_eq!(labels(&s), labels_before);
    assert_eq!(st.selected_layers().len(), 2, "both layers stay selected");
}

/// A request refused before any edit leaves the document's revision alone, so a Fade that was
/// available stays available.
#[test]
fn a_refused_request_with_fill_keeps_the_revision() {
    let (mut s, _, _) = pair(6);
    let (revision, labels_before) = (s.active().unwrap().revision, labels(&s));
    s.execute("edit.autoBlendLayers", json!({"method": "bogus", "contentAwareFill": true})).unwrap_err();
    assert_eq!(s.active().unwrap().revision, revision, "nothing changed, so nothing is restored");
    assert_eq!(labels(&s), labels_before);
}

/// A group lending its one pixel layer (#14206): the stamp is made of the selected entries, so it is
/// named after the group and sits above it, not inside it next to the layer the group lent.
#[test]
fn fill_transparent_areas_stamps_the_group_not_its_layer() {
    let (mut s, left, right) = pair(0);
    s.execute("layer.select", json!({"layer": right.0})).unwrap();
    let r = s.execute("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = LayerId(r["layer"].as_u64().expect("layer.groupLayers names the new group"));
    s.execute("layer.select", json!({"layers": [left.0, group.0]})).unwrap();
    let r = s.execute("edit.autoBlendLayers", json!({"method": "panorama", "seamlessTones": false, "contentAwareFill": true})).unwrap();
    let merged = LayerId(r["merged"].as_u64().expect("Fill Transparent Areas adds a merged layer"));
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.index().parent(merged), None, "beside the group, at the top level");
    assert_eq!(st.doc.layer(group).unwrap().children().map_or(0, <[Layer]>::len), 1, "the group still holds one layer");
    let name = &st.doc.layer(merged).unwrap().name;
    assert!(name.starts_with("G (merged)"), "{name}");
    let root = |id: LayerId| st.doc.layers.iter().position(|l| l.id == id).expect("a top-level layer");
    assert!(root(merged) > root(group), "above the group");
    // G still holds the one layer it lends, so the same selection can blend again.
    s.execute("layer.select", json!({"layers": [left.0, group.0]})).unwrap();
    assert!(s.is_enabled("edit.autoBlendLayers"), "the group still lends its one layer");
}
