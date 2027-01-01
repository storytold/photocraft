//! Dividing several slices at once (#28151): user slices, auto slices, mixed selections with
//! layer-based slices, global part cap, atomicity, and single-step undo.

use photocraft_doc::slices::{self, SliceOrigin};
use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn doc_session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s
}

fn add_layer_with_rect(s: &mut Session, rect: Rect) -> LayerId {
    s.edit("add raster layer", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(rect, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

#[test]
fn divides_two_user_slices_in_one_step_preserving_order_and_single_undo() {
    let mut s = doc_session(600, 400);
    let a = s.execute("slice.new", json!({"name": "A", "rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let b = s.execute("slice.new", json!({"name": "B", "rect": [300, 50, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;

    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();

    let r = s.execute("slice.divide", json!({"slices": [a, b], "horizontal": 3})).unwrap();
    assert!(r.get("skipped").is_none());
    assert_eq!(r["count"], 6);
    let returned_ids: Vec<u32> = r["slices"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    assert_eq!(returned_ids.len(), 6);

    // One history step named "Divide Slices".
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("Divide Slices"));

    // A's pieces come before B's in the slice list, with the expected rects and first-part options.
    let list = &st.doc.slices.list;
    assert_eq!(list.len(), 6);
    let rects: Vec<Rect> = list.iter().map(|sl| sl.rect).collect();
    assert_eq!(
        rects,
        vec![
            Rect::new(100, 100, 250, 133),
            Rect::new(100, 133, 250, 167),
            Rect::new(100, 167, 250, 200),
            Rect::new(300, 50, 450, 83),
            Rect::new(300, 83, 450, 117),
            Rect::new(300, 117, 450, 150),
        ]
    );
    assert_eq!(list[0].name, "A");
    assert_eq!(list[1].name, "");
    assert_eq!(list[3].name, "B");
    assert_eq!(list[4].name, "");
    assert_eq!(list.iter().map(|sl| sl.id).collect::<Vec<_>>(), returned_ids);

    // One Undo restores both A and B; Redo restores all 6 pieces.
    let divided = st.doc.slices.clone();
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.slices, before);
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.slices, divided);
}

#[test]
fn duplicate_targets_are_deduplicated_without_dividing_twice() {
    let mut s = doc_session(600, 400);
    let a = s.execute("slice.new", json!({"name": "A", "rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let b = s.execute("slice.new", json!({"name": "B", "rect": [300, 50, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let a_num = slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id == Some(a)).unwrap().number;

    // Duplicate ID in `slices` and same slice again in `numbers`: each slice is divided once.
    let r = s.execute("slice.divide", json!({"slices": [a, b, a], "numbers": [a_num], "horizontal": 2})).unwrap();
    assert_eq!(r["count"], 4);
    assert_eq!(s.active().unwrap().doc.slices.list.len(), 4);
}

#[test]
fn a_refused_divide_leaves_a_floating_piece_floating() {
    let mut s = doc_session(600, 400);
    let a = s.execute("slice.new", json!({"name": "A", "rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let layer_id = add_layer_with_rect(&mut s, Rect::new(300, 50, 450, 150));
    let layer_slice = s.execute("layer.newLayerBasedSlice", json!({"layer": layer_id.0})).unwrap()["slice"].as_u64().unwrap() as u32;
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    let selection = s.active().unwrap().doc.selection.clone();
    let refused = [
        json!({"slice": layer_slice, "horizontal": 2}),
        json!({"slices": [layer_slice], "horizontal": 2}),
        json!({"slices": [a], "horizontal": 1000, "vertical": 1000}),
        json!({"slices": [a]}),
        json!({"slices": [a], "horizontalSize": 1000}),
    ];
    for p in refused {
        assert!(s.execute("slice.divide", p.clone()).is_err(), "{p}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{p}: the selection still floats");
        assert_eq!(st.history.past_len(), steps, "{p}");
        assert_eq!(st.doc.selection, selection, "{p}");
    }
    // A mixed call still runs: it drops the piece and divides the eligible slice.
    let r = s.execute("slice.divide", json!({"slices": [a, layer_slice], "horizontal": 2})).unwrap();
    assert_eq!(r["skipped"], json!([layer_slice]));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_none());
}

#[test]
fn layer_based_slices_are_skipped_in_mixed_selection_and_refused_alone() {
    let mut s = doc_session(600, 400);
    let a = s.execute("slice.new", json!({"name": "A", "rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let layer_id = add_layer_with_rect(&mut s, Rect::new(300, 50, 450, 150));
    let layer_slice = s.execute("layer.newLayerBasedSlice", json!({"layer": layer_id.0})).unwrap()["slice"].as_u64().unwrap() as u32;
    let layer_number = slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id == Some(layer_slice)).unwrap().number;

    // Passing ONLY layer-based slice(s) is refused cleanly with no history step.
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    assert!(s.execute("slice.divide", json!({"slice": layer_slice, "horizontal": 2})).is_err());
    assert!(s.execute("slice.divide", json!({"number": layer_number, "horizontal": 2})).is_err());
    assert!(s.execute("slice.divide", json!({"slices": [layer_slice], "horizontal": 2})).is_err());
    assert_eq!(s.active().unwrap().doc.slices, before);
    assert_eq!(s.active().unwrap().history.past_len(), past);

    // Passing A and the layer-based slice divides only A and leaves the layer-based slice untouched.
    let r = s.execute("slice.divide", json!({"slices": [a, layer_slice], "numbers": [layer_number], "horizontal": 2})).unwrap();
    assert_eq!(r["count"], 2);
    assert_eq!(r["skipped"], json!([layer_slice]));
    let list = &s.active().unwrap().doc.slices.list;
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].rect, Rect::new(100, 100, 250, 150));
    assert_eq!(list[1].rect, Rect::new(100, 150, 250, 200));
    let untouched = list.iter().find(|sl| sl.id == layer_slice).unwrap();
    assert_eq!(untouched.origin, SliceOrigin::Layer);
    assert_eq!(untouched.layer, Some(layer_id));
    assert_eq!(untouched.rect, Rect::new(300, 50, 450, 150));
}

#[test]
fn divides_multiple_auto_slices_and_user_plus_auto_slices_before_renumbering() {
    let mut s = doc_session(600, 400);
    // One user slice in the middle creates surrounding auto slices (top, left, right, bottom).
    let user_id = s.execute("slice.new", json!({"name": "mid", "rect": [100, 100, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let initial = slices::resolve(&s.active().unwrap().doc);
    let autos: Vec<(usize, Rect)> = initial.iter().filter(|r| r.id.is_none()).map(|r| (r.number, r.rect)).collect();
    assert!(autos.len() >= 2, "expected multiple auto slices around the user slice");
    let (auto1_num, auto1_rect) = autos[0];
    let (auto2_num, auto2_rect) = autos[1];

    // Divide two auto slices by their initial numbers, accepting and rounding JSON floats.
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    let r = s.execute("slice.divide", json!({"numbers": [auto1_num as f64, auto2_num as f64 - 0.25], "vertical": 2})).unwrap();
    assert_eq!(r["count"], 4);
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    assert_eq!(s.active().unwrap().history.entries().last().map(|e| e.as_str()), Some("Divide Slices"));
    let new_ids: Vec<u32> = r["slices"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    let list = &s.active().unwrap().doc.slices.list;
    // The two parts of auto1 cover auto1_rect, and the two parts of auto2 cover auto2_rect.
    let auto1_parts: Vec<Rect> = new_ids[0..2].iter().map(|&id| list.iter().find(|sl| sl.id == id).unwrap().rect).collect();
    let auto2_parts: Vec<Rect> = new_ids[2..4].iter().map(|&id| list.iter().find(|sl| sl.id == id).unwrap().rect).collect();
    assert_eq!(auto1_parts[0].union(&auto1_parts[1]), auto1_rect);
    assert_eq!(auto2_parts[0].union(&auto2_parts[1]), auto2_rect);

    // Single undo restores the original slices (auto slices un-promoted).
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.slices, before);

    // Now divide the user slice AND an auto slice together (mixed `slices` + `numbers`).
    let r = s.execute("slice.divide", json!({"slices": [user_id], "numbers": [auto2_num], "horizontal": 2})).unwrap();
    assert_eq!(r["count"], 4);
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    let new_ids: Vec<u32> = r["slices"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    let list = &s.active().unwrap().doc.slices.list;
    let user_parts: Vec<Rect> = new_ids[0..2].iter().map(|&id| list.iter().find(|sl| sl.id == id).unwrap().rect).collect();
    let auto_parts: Vec<Rect> = new_ids[2..4].iter().map(|&id| list.iter().find(|sl| sl.id == id).unwrap().rect).collect();
    assert_eq!(user_parts[0].union(&user_parts[1]), Rect::new(100, 100, 250, 200));
    assert_eq!(auto_parts[0].union(&auto_parts[1]), auto2_rect);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.slices, before);
}

#[test]
fn max_divide_parts_is_enforced_globally_across_all_targets() {
    let mut s = doc_session(1000, 1000);
    let a = s.execute("slice.new", json!({"rect": [0, 0, 500, 500]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let b = s.execute("slice.new", json!({"rect": [500, 0, 500, 500]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();

    // Each slice makes 60 x 100 = 6,000 parts (under 10,000 individually), but 12,000 total > 10,000.
    let err = s.execute("slice.divide", json!({"slices": [a, b], "horizontal": 60, "vertical": 100})).unwrap_err();
    assert!(err.to_string().contains("10000"), "{err}");
    assert_eq!(s.active().unwrap().doc.slices, before);
    assert_eq!(s.active().unwrap().history.past_len(), past);

    // At the global cap (2 x 50 x 100 = 10,000 total), it succeeds.
    let r = s.execute("slice.divide", json!({"slices": [a, b], "horizontal": 50, "vertical": 100})).unwrap();
    assert_eq!(r["count"], 10_000);
    assert_eq!(s.active().unwrap().doc.slices.list.len(), 10_000);
}

#[test]
fn too_small_or_invalid_target_refuses_atomically_without_history() {
    let mut s = doc_session(600, 400);
    let big = s.execute("slice.new", json!({"rect": [0, 0, 100, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let tiny = s.execute("slice.new", json!({"rect": [200, 0, 100, 2]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();

    for params in [
        // `tiny` is only 2px tall, so dividing into 3 fails atomically.
        json!({"slices": [big, tiny], "horizontal": 3}),
        // Unknown slice id in list.
        json!({"slices": [big, 9999], "horizontal": 2}),
        // Unknown slice number in list.
        json!({"numbers": [1, 9999], "horizontal": 2}),
        // Numbers must be present and positive after rounding.
        json!({"numbers": [0], "horizontal": 2}),
        json!({"numbers": [0.49], "horizontal": 2}),
        json!({"numbers": [null], "horizontal": 2}),
        // Empty target list.
        json!({"slices": [], "horizontal": 2}),
        json!({"numbers": [], "horizontal": 2}),
        // Mixing singular and plural target forms.
        json!({"slice": big, "slices": [tiny], "horizontal": 2}),
    ] {
        assert!(s.execute("slice.divide", params.clone()).is_err(), "expected error for {params}");
        assert_eq!(s.active().unwrap().doc.slices, before, "nothing changed for {params}");
        assert_eq!(s.active().unwrap().history.past_len(), past, "no history step for {params}");
    }
}

#[test]
fn pixel_size_cuts_refuse_slices_with_an_empty_axis() {
    let mut s = doc_session(100, 100);
    let big = s.execute("slice.new", json!({"rect": [20, 20, 40, 40]})).unwrap()["slice"].as_u64().unwrap();
    let narrow = s.execute("slice.new", json!({"rect": [0, 0, 1, 40]})).unwrap()["slice"].as_u64().unwrap();
    let short = s.execute("slice.new", json!({"rect": [10, 0, 40, 1]})).unwrap()["slice"].as_u64().unwrap();
    s.execute("image.imageSize", json!({"width": 25, "height": 25})).unwrap();
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    assert!(before.get(narrow as u32).unwrap().rect.is_empty());
    assert!(before.get(short as u32).unwrap().rect.is_empty());

    for (empty, size_key) in [(narrow, "verticalSize"), (short, "horizontalSize")] {
        for params in [json!({"slice": empty, (size_key): 2}), json!({"slices": [big, empty], (size_key): 2})] {
            let err = s.execute("slice.divide", params).unwrap_err();
            assert!(err.to_string().contains("too small"), "{err}");
            assert_eq!(s.active().unwrap().doc.slices, before);
            assert_eq!(s.active().unwrap().history.past_len(), past);
        }
    }
}

#[test]
fn single_slice_id_and_number_calls_keep_existing_behavior() {
    let mut s = doc_session(200, 100);
    let id = s.execute("slice.new", json!({"name": "solo", "rect": [0, 0, 100, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let past = s.active().unwrap().history.past_len();

    let r = s.execute("slice.divide", json!({"slice": id, "horizontal": 2})).unwrap();
    assert_eq!(r["count"], 2);
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
    assert_eq!(s.active().unwrap().history.entries().last().map(|e| e.as_str()), Some("Divide Slices"));
    assert!(s.undo());

    // Dividing an auto slice by single `number`.
    let auto_num = slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id.is_none()).unwrap().number;
    let r = s.execute("slice.divide", json!({"number": auto_num, "vertical": 2})).unwrap();
    assert_eq!(r["count"], 2);
    assert_eq!(s.active().unwrap().doc.slices.list.len(), 3);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.slices.list.len(), 1);
}

#[test]
fn one_part_targets_are_left_unchanged_and_not_counted_or_promoted() {
    let mut s = doc_session(600, 400);
    // Placing `big` at y = 30 creates a 30px-tall auto slice along the top edge.
    let big = s.execute("slice.new", json!({"name": "Big", "rect": [0, 30, 150, 100]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let small = s.execute("slice.new", json!({"name": "Small", "rect": [300, 30, 40, 30]})).unwrap()["slice"].as_u64().unwrap() as u32;
    let small_auto_num =
        slices::resolve(&s.active().unwrap().doc).into_iter().find(|r| r.id.is_none() && r.rect.height() == 30).expect("expected 30px-tall auto slice").number;

    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();

    // Only 1x1 targets (user + auto) are still refused with no promotion or history step.
    assert!(s.execute("slice.divide", json!({"slices": [small], "numbers": [small_auto_num], "horizontalSize": 50})).is_err());
    assert_eq!(s.active().unwrap().doc.slices, before);
    assert_eq!(s.active().unwrap().history.past_len(), past);

    // Mixed with a larger slice: only `big` splits (into 2 parts); `small` stays untouched, `small_auto` stays auto.
    let r = s.execute("slice.divide", json!({"slices": [big, small], "numbers": [small_auto_num], "horizontalSize": 50})).unwrap();
    assert_eq!(r["count"], 2);
    let returned_ids: Vec<u32> = r["slices"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    assert_eq!(returned_ids.len(), 2);
    assert!(!returned_ids.contains(&small));

    let list = &s.active().unwrap().doc.slices.list;
    // 2 parts from `big` + 1 untouched `small`; `small_auto` was NOT promoted to a stored user slice.
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].rect, Rect::new(0, 30, 150, 80));
    assert_eq!(list[1].rect, Rect::new(0, 80, 150, 130));
    assert_eq!(list[2].id, small);
    assert_eq!(list[2].rect, Rect::new(300, 30, 340, 60));

    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.slices, before);
}
