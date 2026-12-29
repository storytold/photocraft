//! Combine Slices merges two user slices into one of their bounding box (#26579).

use photocraft_doc::Layer;
use photocraft_doc::slices::SliceOrigin;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// The issue's document: 600 x 400 with user slices A, B and C drawn in that order.
fn three_slices() -> (Session, [u32; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let mut draw = |r: [i32; 4]| s.execute("slice.new", json!({"rect": r})).unwrap()["slice"].as_u64().unwrap() as u32;
    let ids = [draw([100, 100, 150, 100]), draw([300, 50, 150, 100]), draw([350, 250, 150, 100])];
    (s, ids)
}

fn ids(s: &Session) -> Vec<u32> {
    s.active().unwrap().doc.slices.list.iter().map(|sl| sl.id).collect()
}

#[test]
fn two_user_slices_become_one_of_their_bounding_box_with_the_lower_ones_id_and_place() {
    let (mut s, [a, b, c]) = three_slices();
    s.execute("slice.set", json!({"slice": a, "name": "kept", "url": "a.html"})).unwrap();
    s.execute("slice.set", json!({"slice": b, "name": "dropped", "url": "b.html"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let r = s.execute("slice.combine", json!({"slices": [a, b]})).unwrap();
    assert_eq!(r["slice"], json!(a));
    let st = s.active().unwrap();
    assert_eq!(ids(&s), vec![a, c], "A keeps its place under C, and B is gone");
    let combined = st.doc.slices.get(a).unwrap();
    assert_eq!(combined.rect, Rect::new(100, 50, 450, 200));
    assert_eq!(combined.origin, SliceOrigin::User);
    assert_eq!((combined.name.as_str(), combined.url.as_str()), ("kept", "a.html"), "the kept slice keeps its own options");
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("Combine Slices"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(ids(&s), vec![a, b, c]);
    let st = s.active().unwrap();
    assert_eq!(st.doc.slices.get(a).unwrap().rect, Rect::new(100, 100, 250, 200), "A returns to its original rect");
    assert_eq!(st.doc.slices.get(b).unwrap().rect, Rect::new(300, 50, 450, 150), "B returns to its original rect");
    assert_eq!(st.doc.slices.get(b).unwrap().name, "dropped");
}

#[test]
fn the_order_of_the_ids_does_not_change_which_slice_is_kept() {
    let (mut s, [a, b, c]) = three_slices();
    let r = s.execute("slice.combine", json!({"slices": [b, a]})).unwrap();
    assert_eq!(r["slice"], json!(a), "the lower slice keeps its id whichever id comes first");
    assert_eq!(ids(&s), vec![a, c], "A keeps its place under C");
    assert_eq!(s.active().unwrap().doc.slices.get(a).unwrap().rect, Rect::new(100, 50, 450, 200));
}

#[test]
fn fewer_than_two_user_slices_is_an_error_that_changes_nothing() {
    let (mut s, [a, b, _]) = three_slices();
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 20), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        *active = Some(doc.insert_above(None, l));
        Ok(())
    })
    .unwrap();
    let layer_slice = s.execute("layer.newLayerBasedSlice", json!({})).unwrap()["slice"].as_u64().unwrap() as u32;
    let slices = s.active().unwrap().doc.slices.clone();
    let steps = s.active().unwrap().history.past_len();
    for p in
        [json!({"slices": [a]}), json!({"slices": [a, a]}), json!({"slices": [a, layer_slice]}), json!({"slices": [a, 999]}), json!({"slices": []}), json!({})]
    {
        assert!(s.execute("slice.combine", p.clone()).is_err(), "{p}");
        assert_eq!(s.active().unwrap().doc.slices, slices, "{p}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{p}");
    }
    assert!(s.execute("slice.combine", json!({"slices": [a, b]})).is_ok(), "the same document combines two user slices");
}

#[test]
fn a_list_of_other_than_two_different_slices_is_refused_even_when_it_names_two() {
    let (mut s, [a, b, c]) = three_slices();
    let slices = s.active().unwrap().doc.slices.clone();
    let steps = s.active().unwrap().history.past_len();
    for p in [json!({"slices": [a, b, b]}), json!({"slices": [a, a, b]}), json!({"slices": [a, b, a]}), json!({"slices": [a, b, c]})] {
        assert!(!s.is_enabled_with("slice.combine", &p), "{p}");
        assert!(s.execute("slice.combine", p.clone()).is_err(), "{p}");
        assert_eq!(s.active().unwrap().doc.slices, slices, "{p}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{p}");
    }
}

#[test]
fn a_refused_call_leaves_a_floating_piece_floating() {
    let (mut s, [a, b, _]) = three_slices();
    s.execute("layer.new.layer", json!({})).unwrap();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    for p in [Value::Null, json!({}), json!({"slices": [a]}), json!({"slices": [a, b, b]})] {
        assert!(s.execute("slice.combine", p.clone()).is_err(), "{p}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{p}: the selection still floats");
        assert_eq!(st.history.past_len(), steps, "{p}");
    }
}

#[test]
fn the_enabled_check_with_the_selected_slices_greys_one_and_allows_two() {
    let (s, [a, b, _]) = three_slices();
    let with = |slices: Value| s.is_enabled_with("slice.combine", &json!({"slices": slices}));
    assert!(!with(json!([a])), "one selected slice, though the document has three");
    assert!(with(json!([a, b])));
    assert!(s.is_enabled("slice.combine"), "the menu-wide query, with no selection, sees the document's slices");
    assert!(!s.is_enabled_with("slice.combine", &json!({})), "a call without slices is refused before it runs");
}
