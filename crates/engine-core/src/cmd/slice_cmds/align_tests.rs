//! Align and Distribute for the selected user slices (#26577), with the rectangles measured in the
//! reference application on a 600 x 400 document. Rectangles here are [left, top, right, bottom].

use crate::{EngineError, Session};
use photocraft_geom::Rect;
use serde_json::{Value, json};

fn doc_with(rects: &[[i32; 4]]) -> (Session, Vec<u32>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let ids =
        rects.iter().map(|[l, t, r, b]| s.execute("slice.new", json!({"rect": [l, t, r - l, b - t]})).unwrap()["slice"].as_u64().unwrap() as u32).collect();
    (s, ids)
}

fn rect_of(s: &Session, id: u32) -> Rect {
    s.active().unwrap().doc.slices.get(id).unwrap().rect
}

fn ltrb([l, t, r, b]: [i32; 4]) -> Rect {
    Rect::new(l, t, r, b)
}

/// Runs `cmd`, checks it is one history step named `label` that one undo takes back, and returns
/// the rectangles it left.
fn run_one_step(s: &mut Session, cmd: &str, params: Value, label: &str, ids: &[u32]) -> Vec<Rect> {
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    s.execute(cmd, params).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{cmd} is one history step");
    assert_eq!(history.entries().last().map(|e| e.as_str()), Some(label));
    let after = ids.iter().map(|id| rect_of(s, *id)).collect();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.slices, before, "one undo restores every slice");
    after
}

const A: [i32; 4] = [100, 100, 250, 200];
const B: [i32; 4] = [300, 50, 450, 150];

#[test]
fn align_moves_the_slices_to_the_edge_or_centre_of_their_union() {
    let (mut s, ids) = doc_with(&[A, B]);
    for (edge, a, b) in [
        ("left", A, [100, 50, 250, 150]),
        ("horizontalCenter", [200, 100, 350, 200], [200, 50, 350, 150]),
        ("right", [300, 100, 450, 200], B),
        ("top", [100, 50, 250, 150], B),
        ("verticalCenter", [100, 75, 250, 175], [300, 75, 450, 175]),
        ("bottom", A, [300, 100, 450, 200]),
    ] {
        let after = run_one_step(&mut s, "slice.align", json!({"slices": ids, "edge": edge}), "Align Slices", &ids);
        assert_eq!(after, vec![ltrb(a), ltrb(b)], "align {edge}");
    }
}

const P: [i32; 4] = [20, 20, 80, 60];
const Q: [i32; 4] = [200, 100, 300, 180];
const R: [i32; 4] = [450, 250, 500, 280];

#[test]
fn distribute_keeps_the_outer_slices_and_spaces_the_middle_one_rounding_half_pixels_down() {
    let (mut s, ids) = doc_with(&[P, Q, R]);
    // The selection order does not decide which slices are outermost.
    let given = json!([ids[2], ids[0], ids[1]]);
    for (edge, q) in [
        ("top", [200, 135, 300, 215]),
        // 112.5 rounds down to 112.
        ("verticalCenter", [200, 112, 300, 192]),
        ("bottom", [200, 90, 300, 170]),
        ("left", [235, 100, 335, 180]),
        // 212.5 rounds down to 212.
        ("horizontalCenter", [212, 100, 312, 180]),
        ("right", [190, 100, 290, 180]),
    ] {
        let after = run_one_step(&mut s, "slice.distribute", json!({"slices": given, "edge": edge}), "Distribute Slices", &ids);
        assert_eq!(after, vec![ltrb(P), ltrb(q), ltrb(R)], "distribute {edge}");
    }
}

#[test]
fn unmeasured_distribute_modes_are_refused_as_not_supported_and_change_nothing() {
    let (mut s, ids) = doc_with(&[P, Q, R]);
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    for edge in ["vertical", "horizontal", "spacingVertical", "spacingHorizontal"] {
        let err = s.execute("slice.distribute", json!({"slices": ids, "edge": edge})).unwrap_err();
        assert!(err.to_string().contains("not supported yet"), "{edge}: {err}");
        assert_eq!(s.active().unwrap().doc.slices, before, "{edge} leaves the slices");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{edge} adds no history step");
    }
}

#[test]
fn too_few_slices_an_unknown_edge_or_an_unknown_slice_are_errors_that_change_nothing() {
    let (mut s, ids) = doc_with(&[P, Q, R]);
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    for (cmd, params) in [
        ("slice.align", json!({"slices": [ids[0]], "edge": "left"})),
        // A repeated id is one slice.
        ("slice.align", json!({"slices": [ids[0], ids[0]], "edge": "left"})),
        ("slice.distribute", json!({"slices": [ids[0], ids[1]], "edge": "left"})),
        ("slice.align", json!({"slices": ids, "edge": "middle"})),
        ("slice.distribute", json!({"slices": ids, "edge": "middle"})),
        ("slice.align", json!({"slices": ids})),
        ("slice.align", json!({"slices": [ids[0], 9999], "edge": "left"})),
    ] {
        // A parameter error, not a disabled command: the document has slices and they are unlocked.
        let err = s.execute(cmd, params.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {params}: {err:?}");
        assert_eq!(s.active().unwrap().doc.slices, before, "{cmd} {params}");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{cmd} {params}");
    }
}

#[test]
fn a_layer_based_slice_among_the_selected_is_refused_and_nothing_moves() {
    let (mut s, ids) = doc_with(&[A, B]);
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = photocraft_doc::Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(Rect::new(400, 300, 450, 350), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        *active = Some(doc.insert_above(None, l));
        Ok(())
    })
    .unwrap();
    let layer_slice = s.execute("layer.newLayerBasedSlice", json!({})).unwrap()["slice"].as_u64().unwrap();
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    for (cmd, edge) in [("slice.align", "left"), ("slice.distribute", "top")] {
        let err = s.execute(cmd, json!({"slices": [ids[0], ids[1], layer_slice], "edge": edge})).unwrap_err();
        assert!(err.to_string().contains("not a user slice"), "{cmd}: {err}");
        assert_eq!(s.active().unwrap().doc.slices, before, "{cmd}");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{cmd}");
    }
}

/// Slices at `rects`, which may reach past the canvas: `slice.new` clips to it, `slice.set` keeps a
/// rectangle that still overlaps it.
fn doc_with_partly_off(rects: &[[i32; 4]]) -> (Session, Vec<u32>) {
    let (mut s, ids) = doc_with(&vec![[0, 0, 10, 10]; rects.len()]);
    for (id, [l, t, r, b]) in ids.iter().zip(rects) {
        s.execute("slice.set", json!({"slice": id, "rect": [l, t, r - l, b - t]})).unwrap();
        assert_eq!(rect_of(&s, *id), Rect::new(*l, *t, *r, *b), "stored as given");
    }
    (s, ids)
}

/// Checks `cmd` fails with a message containing `needle`, leaves every slice and adds no step.
fn refused(s: &mut Session, cmd: &str, params: Value, needle: &str) {
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    let err = s.execute(cmd, params.clone()).unwrap_err();
    assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {params}: {err:?}");
    assert!(err.to_string().contains(needle), "{cmd} {params}: {err}");
    assert_eq!(s.active().unwrap().doc.slices, before, "{cmd} {params}");
    assert_eq!(s.active().unwrap().history.past_len(), past, "{cmd} {params}");
}

#[test]
fn a_negative_half_pixel_target_is_refused_because_its_rounding_was_not_measured() {
    // Slices that only partly overlap the canvas can have negative edges. Distributing left edges
    // -51, -30 and 0 puts the middle one at -25.5.
    let (mut s, ids) = doc_with_partly_off(&[[-51, 10, 49, 40], [-30, 60, 70, 90], [0, 110, 100, 140]]);
    refused(&mut s, "slice.distribute", json!({"slices": ids, "edge": "left"}), "not supported yet");
    // Aligning vertical centres: the union spans -51..50 (centre -0.5), so the 30 px tall slice
    // would get its top at -15.5.
    let (mut s, ids) = doc_with_partly_off(&[[10, -51, 60, 50], [100, -20, 150, 10]]);
    refused(&mut s, "slice.align", json!({"slices": ids, "edge": "verticalCenter"}), "not supported yet");
}

#[test]
fn a_slice_aligned_off_the_canvas_is_refused_and_nothing_moves() {
    // The first slice reaches far left of the canvas; aligning left edges would put the second one
    // wholly outside it, where it could no longer be listed or selected.
    let (mut s, ids) = doc_with_partly_off(&[[-10000, 100, 100, 200], B]);
    refused(&mut s, "slice.align", json!({"slices": ids, "edge": "left"}), "leave the canvas");
}

/// Floats a selection over a new layer: a piece that moved but is not dropped yet.
fn float_a_piece(s: &mut Session) {
    s.execute("layer.new.layer", json!({})).unwrap();
    // An empty layer's pixels cannot float; its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the selection floats");
}

#[test]
fn a_refused_call_leaves_a_floating_piece_floating() {
    let (mut s, ids) = doc_with(&[P, Q, R]);
    float_a_piece(&mut s);
    let before = s.active().unwrap().doc.slices.clone();
    let past = s.active().unwrap().history.past_len();
    for (cmd, params) in [
        ("slice.align", json!({"slices": [ids[0]], "edge": "left"})),
        ("slice.align", json!({"slices": [ids[0], 9999], "edge": "left"})),
        ("slice.align", json!({"slices": ids, "edge": "middle"})),
        ("slice.align", json!({"slices": ids})),
        ("slice.align", json!({"edge": "left"})),
        ("slice.align", json!({"edge": "left", "slices": 1})),
        ("slice.align", Value::Null),
        ("slice.distribute", json!({"slices": [ids[0], ids[1]], "edge": "left"})),
        ("slice.distribute", json!({"slices": ids, "edge": "spacingVertical"})),
        ("slice.distribute", json!({"slices": ids, "edge": "middle"})),
        ("slice.distribute", json!({"edge": "left"})),
        ("slice.distribute", json!({"edge": "left", "slices": 1})),
        ("slice.distribute", Value::Null),
    ] {
        assert!(matches!(s.precheck(cmd, &params), Err(EngineError::BadParams { .. })), "{cmd} {params}");
        let err = s.execute(cmd, params.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{cmd} {params}: {err:?}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{cmd} {params}: the selection still floats");
        assert_eq!(st.doc.slices, before, "{cmd} {params}");
        assert_eq!(st.history.past_len(), past, "{cmd} {params}: no history step");
    }
}

#[test]
fn locked_or_empty_slices_stay_disabled_and_keep_a_floating_piece() {
    for locked in [true, false] {
        let (mut s, ids) = doc_with(if locked { &[P, Q, R] } else { &[] });
        if locked {
            s.execute("view.lockSlices", json!({"on": true})).unwrap();
        }
        float_a_piece(&mut s);
        let past = s.active().unwrap().history.past_len();
        for params in [
            json!({}),
            Value::Null,
            json!({"edge": "left"}),
            json!({"slices": 1, "edge": "left"}),
            json!({"slices": ids, "edge": "left"}),
            json!({"slices": ids, "edge": "middle"}),
        ] {
            for cmd in ["slice.align", "slice.distribute"] {
                assert!(matches!(s.precheck(cmd, &params), Err(EngineError::Disabled(..))), "{cmd} {params}");
                let err = s.execute(cmd, params.clone()).unwrap_err();
                assert!(matches!(err, EngineError::Disabled(..)), "{cmd} {params}: {err:?}");
                let st = s.active().unwrap();
                assert!(crate::float_cmds::floating(st).is_some(), "{cmd} {params}: the selection still floats");
                assert_eq!(st.history.past_len(), past, "{cmd} {params}: no history step");
            }
        }
    }
}

#[test]
fn align_uses_the_first_stored_match_and_keeps_distinct_ids_in_request_order() {
    let (mut s, ids) = doc_with(&[P, Q, R]);
    s.edit("load a duplicate ID", |doc, _| {
        let mut duplicate = doc.slices.get(ids[2]).unwrap().clone();
        duplicate.rect = ltrb(B);
        doc.slices.list.push(duplicate);
        Ok(())
    })
    .unwrap();
    let result = s.execute("slice.align", json!({"edge": "left", "slices": [ids[2], ids[0], ids[2], ids[1]]})).unwrap();
    let order: Vec<_> = result["slices"].as_array().unwrap().iter().map(|row| row["slice"].as_u64().unwrap()).collect();
    assert_eq!(order, [ids[2], ids[0], ids[1]].map(u64::from));
    assert_eq!(rect_of(&s, ids[2]), Rect::new(P[0], R[1], P[0] + R[2] - R[0], R[3]));
    assert_eq!(s.active().unwrap().doc.slices.list.last().unwrap().rect, ltrb(B));
}

#[test]
fn a_refused_move_leaves_a_floating_piece_floating() {
    // The computed rectangles are judged before the piece is placed too: a slice that would leave
    // the canvas, and a negative half pixel.
    let (mut s, ids) = doc_with_partly_off(&[[-51, 10, 49, 40], [-30, 60, 70, 90], [0, 110, 100, 140]]);
    float_a_piece(&mut s);
    let past = s.active().unwrap().history.past_len();
    let err = s.execute("slice.distribute", json!({"slices": ids, "edge": "left"})).unwrap_err();
    assert!(err.to_string().contains("not supported yet"), "{err}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "distribute: the selection still floats");
    assert_eq!(st.history.past_len(), past, "distribute: no history step");

    let (mut s, ids) = doc_with_partly_off(&[[-10000, 100, 100, 200], B]);
    float_a_piece(&mut s);
    let past = s.active().unwrap().history.past_len();
    let err = s.execute("slice.align", json!({"slices": ids, "edge": "left"})).unwrap_err();
    assert!(err.to_string().contains("leave the canvas"), "{err}");
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "align: the selection still floats");
    assert_eq!(st.history.past_len(), past, "align: no history step");
}

#[test]
fn a_call_that_moves_slices_drops_a_floating_piece_first() {
    for (cmd, edge) in [("slice.align", "left"), ("slice.distribute", "left")] {
        let (mut s, ids) = doc_with(&[P, Q, R]);
        float_a_piece(&mut s);
        s.execute(cmd, json!({"slices": ids, "edge": edge})).unwrap();
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "{cmd}: the piece was placed before the slices moved");
    }
}
