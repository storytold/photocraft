//! `layer.setPosition` places a layer at an absolute document position in one step (#11265):
//! the anchor point of the bounds `layer.list` reports lands on the given point.

use photocraft_engine::Session;
use serde_json::{Value, json};

/// A 100 x 80 document with a new layer holding a 20 x 10 red block at (5, 5); returns its id.
fn doc_with_block() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    let id = block(&mut s, "Block", [5, 5, 20, 10]);
    (s, id)
}

/// A new layer named `name` with a red block at `[x, y, w, h]`; it is the active layer after.
fn block(s: &mut Session, name: &str, [x, y, w, h]: [i32; 4]) -> u64 {
    let id = s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
    s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    id
}

/// The layer's `bounds` as `layer.list` reports them (`[x, y, w, h]`), from its flat listing.
fn listed_bounds(s: &mut Session, id: u64) -> Value {
    let list = s.execute("layer.list", json!({"flat": true})).unwrap();
    list["layers"].as_array().unwrap().iter().find(|l| l["id"] == id).map(|l| l["bounds"].clone()).unwrap()
}

fn past_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Done when: one call places the layer's top-left corner on (x, y), as one History step that
/// Undo takes back, and the reply carries the bounds `layer.list` then reports.
#[test]
fn places_the_top_left_corner_in_one_undoable_step() {
    let (mut s, id) = doc_with_block();
    let before = listed_bounds(&mut s, id);
    assert_eq!(before, json!([5, 5, 20, 10]));
    let steps = past_len(&s);
    let r = s.execute("layer.setPosition", json!({"layer": id, "x": 40, "y": 30})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), json!([40, 30, 20, 10]), "the corner lands on the point, the size is kept");
    assert_eq!(r["bounds"], listed_bounds(&mut s, id), "the reply reports the new bounds");
    assert_eq!(past_len(&s), steps + 1, "one History step");
    // Placing it again at the same point changes nothing: the delta comes from where it is now.
    s.execute("layer.setPosition", json!({"layer": id, "x": 40, "y": 30})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), json!([40, 30, 20, 10]));
    assert_eq!(past_len(&s), steps + 1, "a placement that moves nothing adds no step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), before, "Undo puts the layer back");
}

/// Done when: without `layer` the active layer is placed, and an anchor places that point of the
/// bounds: the middle for `center`, the far edges for `bottomRight`.
#[test]
fn an_anchor_places_that_point_of_the_bounds() {
    let (mut s, id) = doc_with_block();
    // The block (20 x 10) is the active layer: its middle is 10 px right and 5 px down of its corner.
    s.execute("layer.setPosition", json!({"x": 50, "y": 40, "anchor": "center"})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), json!([40, 35, 20, 10]));
    // bottomRight: the right and bottom edges end at the point.
    s.execute("layer.setPosition", json!({"layer": id, "x": 100, "y": 80, "anchor": "bottomRight"})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), json!([80, 70, 20, 10]));
    // top: the middle of the top edge.
    s.execute("layer.setPosition", json!({"layer": id, "x": 30, "y": 0, "anchor": "top"})).unwrap();
    assert_eq!(listed_bounds(&mut s, id), json!([20, 0, 20, 10]));
}

/// Done when: a group is placed by the union of its children, which move together and keep
/// their places relative to each other.
#[test]
fn a_group_moves_its_children_together() {
    let (mut s, a) = doc_with_block();
    let b = block(&mut s, "Other", [50, 20, 10, 30]);
    s.execute("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().doc.layers.last().unwrap().id.0;
    // The group spans (5, 5) to (60, 50).
    assert_eq!(listed_bounds(&mut s, group), json!([5, 5, 55, 45]));
    s.execute("layer.setPosition", json!({"layer": group, "x": 0, "y": 0})).unwrap();
    assert_eq!(listed_bounds(&mut s, group), json!([0, 0, 55, 45]));
    assert_eq!(listed_bounds(&mut s, a), json!([0, 0, 20, 10]), "each child moved by the group's delta");
    assert_eq!(listed_bounds(&mut s, b), json!([45, 15, 10, 30]));
}

/// Done when: linked layers follow, as they do for a move.
#[test]
fn linked_layers_follow() {
    let (mut s, a) = doc_with_block();
    let b = block(&mut s, "Linked", [60, 40, 10, 10]);
    s.execute("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    s.execute("layer.linkLayers", json!({"linked": true})).unwrap();
    s.execute("layer.setPosition", json!({"layer": a, "x": 15, "y": 25})).unwrap();
    assert_eq!(listed_bounds(&mut s, a), json!([15, 25, 20, 10]));
    assert_eq!(listed_bounds(&mut s, b), json!([70, 60, 10, 10]), "moved by the same (10, 20)");
}

/// Done when: what a move refuses, placing refuses too (a position lock, a hidden layer), and bad
/// input is an error; none of them moves the layer or adds a step.
#[test]
fn refusals_leave_the_layer_where_it_is() {
    let (mut s, id) = doc_with_block();
    let empty = s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap()["layer"].as_u64().unwrap();
    let at = listed_bounds(&mut s, id);
    let refused = |s: &mut Session, params: Value, why: &str| {
        let steps = past_len(s);
        let r = s.execute("layer.setPosition", params.clone());
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains(why)), "{params}: {r:?}");
        assert_eq!(listed_bounds(s, id), at, "{params}: the layer stays put");
        assert_eq!(past_len(s), steps, "{params}: no History step");
    };
    refused(&mut s, json!({"layer": id, "x": 1}), "`y`");
    refused(&mut s, json!({"layer": id, "x": 1, "y": 1, "anchor": "middle"}), "anchor");
    refused(&mut s, json!({"layer": id, "x": 1, "y": 1, "dx": 4}), "dx");
    refused(&mut s, json!({"layer": id, "x": 3_000_000_000_i64, "y": 1}), "32-bit");
    refused(&mut s, json!({"layer": empty, "x": 1, "y": 1}), "no pixels");
    s.execute("layer.select", json!({"layer": id})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    refused(&mut s, json!({"layer": id, "x": 1, "y": 1}), "lock");
    s.execute("layer.lockLayers", json!({"position": false})).unwrap();
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut s, json!({"layer": id, "x": 1, "y": 1}), "hidden");
}
