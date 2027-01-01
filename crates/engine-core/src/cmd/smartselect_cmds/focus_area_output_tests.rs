//! Focus Area Output To: selection, layer mask, new layer (with/without mask), and new document
//! (with/without mask), plus invalid-value rejection, nothing-found no-op, undo, and Select and
//! Mask regressions (#27014).

use super::*;

const W: i32 = 240;
const H: i32 = 160;
/// Sharp checkerboard square on a flat light-grey Background.
const SQUARE: Rect = Rect::new(80, 40, 160, 120);
const INSIDE: (i32, i32) = (120, 80);
const OUTSIDE: (i32, i32) = (10, 10);

const ALL_OUTPUTS: [&str; 6] = ["selection", "layerMask", "newLayer", "newLayerWithMask", "newDocument", "newDocumentWithMask"];

/// A document with a sharp checkerboard in [`SQUARE`] on a smooth light-grey Background.
fn sharp_document(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "Untitled-1", "width": W, "height": H, "mode": mode, "depth": depth})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let n = surf.channels();
        let alpha = surf.format().alpha;
        let color_channels = if alpha { n - 1 } else { n };
        let mut data = Vec::with_capacity((W * H) as usize * n);
        for (y, x) in (0..H).flat_map(|y| (0..W).map(move |x| (y, x))) {
            let v = if SQUARE.contains(x, y) { if (x / 8 + y / 8) % 2 == 0 { 20.0 / 255.0 } else { 235.0 / 255.0 } } else { 0.8 };
            data.extend(std::iter::repeat_n(v, color_channels));
            if alpha {
                data.push(1.0);
            }
        }
        surf.write_region(Rect::new(0, 0, W, H), &data);
        Ok(())
    })
    .unwrap();
    s
}

/// A flat uniform document where Focus Area finds nothing.
fn flat_document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
    s
}

#[test]
fn invalid_output_is_refused_with_valid_list_and_changes_nothing() {
    let mut s = sharp_document("rgb", 8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 8, "dy": 4})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let before = s.active().unwrap();
    let doc_before = before.doc.clone();
    let steps_before = before.history.past_len();
    let docs_before = s.documents().len();

    for bad_value in [json!("bogus"), json!(""), json!("mask"), json!(42), json!(true), json!(null)] {
        let err = s.execute("select.focusArea", json!({"output": bad_value})).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, EngineError::BadParams { .. }), "{bad_value}: {msg}");
        for valid in ALL_OUTPUTS {
            assert!(msg.contains(valid), "{bad_value}: error should list {valid}: {msg}");
        }
        let after = s.active().unwrap();
        assert!(crate::float_cmds::floating(after).is_some(), "{bad_value}: floating selection dropped");
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc_before), "{bad_value}: doc changed");
        assert_eq!(after.history.past_len(), steps_before, "{bad_value}: history changed");
        assert_eq!(s.documents().len(), docs_before, "{bad_value}: document count changed");
    }
}

#[test]
fn selection_and_layer_mask_outputs_and_single_undo() {
    // Explicit "selection" output.
    let mut s = sharp_document("rgb", 8);
    let before_steps = s.active().unwrap().history.past_len();
    s.execute("select.focusArea", json!({"output": "selection"})).unwrap();
    let d = s.active().unwrap();
    let sel = d.doc.selection.as_ref().expect("selection created");
    assert!(sel.sample_channel(INSIDE.0, INSIDE.1, 0) > 0.5);
    assert!(sel.sample_channel(OUTSIDE.0, OUTSIDE.1, 0) < 0.5);
    assert_eq!(d.history.past_len(), before_steps + 1);
    assert_eq!(d.history.undo_label(), Some("Focus Area"));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_none());

    // "layerMask" output: promotes Background to Layer 0 with mask, clears prior selection, single Undo restores Background.
    let mut s = sharp_document("rgb", 8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    let before_steps = s.active().unwrap().history.past_len();
    assert!(s.active().unwrap().doc.background().is_some());

    let r = s.execute("select.focusArea", json!({"output": "layerMask"})).unwrap();
    assert_eq!(r["output"], "layerMask");
    assert_eq!(r["selected"], false);
    let d = s.active().unwrap();
    assert_eq!(d.doc.layers.len(), 1);
    assert!(d.doc.background().is_none(), "Background should be promoted");
    assert_eq!(d.doc.layers[0].name, "Layer 0");
    let mask = d.doc.layers[0].mask.as_ref().expect("layer mask added");
    assert!(mask.value(INSIDE.0, INSIDE.1) > 0.5);
    assert!(mask.value(OUTSIDE.0, OUTSIDE.1) < 0.5);
    assert!(d.doc.selection.is_none());
    assert_eq!(d.history.past_len(), before_steps + 1);
    assert_eq!(d.history.undo_label(), Some("Focus Area"));

    s.execute("edit.undo", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(d.doc.background().is_some(), "Undo must restore Background");
    assert_eq!(d.doc.layers[0].name, "Background");
    assert!(d.doc.layers[0].mask.is_none());
    assert!(d.doc.selection.is_some());
}

#[test]
fn new_layer_output_and_single_undo() {
    // "newLayer" on Background -> "Background copy", masked pixels, no mask, Background hidden, single Undo.
    let mut s = sharp_document("rgb", 8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    let bg_id = s.active().unwrap().active_layer.unwrap();
    let before_steps = s.active().unwrap().history.past_len();

    let r = s.execute("select.focusArea", json!({"output": "newLayer"})).unwrap();
    assert_eq!(r["output"], "newLayer");
    assert_eq!(r["selected"], false);
    let new_id = LayerId(r["layer"].as_u64().unwrap());
    let d = s.active().unwrap();
    assert_eq!(d.doc.layers.len(), 2);
    assert_eq!(d.active_layer, Some(new_id));
    assert_eq!(d.doc.layers[1].id, new_id, "new layer sits above source");
    assert_eq!(d.doc.layers[1].name, "Background copy");
    assert!(d.doc.layers[1].mask.is_none());
    assert!(d.doc.layers[1].visible);
    assert!(!d.doc.layers[0].visible, "source layer is hidden");
    assert!(d.doc.selection.is_none());
    let surf = d.doc.layers[1].surface().unwrap();
    assert!(surf.pixel(INSIDE.0, INSIDE.1)[3] > 0.5);
    assert_eq!(surf.pixel(OUTSIDE.0, OUTSIDE.1)[3], 0.0);
    assert_eq!(d.history.past_len(), before_steps + 1);
    assert_eq!(d.history.undo_label(), Some("Focus Area"));

    s.execute("edit.undo", json!({})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.doc.layers.len(), 1);
    assert_eq!(d.active_layer, Some(bg_id));
    assert!(d.doc.layers[0].visible);
    assert!(d.doc.selection.is_some());
}

#[test]
fn new_layer_with_mask_output_and_single_undo() {
    // "newLayerWithMask" on a named layer -> "<name> copy", all pixels intact + mask, source hidden, single Undo.
    let mut s = sharp_document("rgb", 8);
    s.execute("layer.duplicate", json!({"name": "Photo"})).unwrap();
    let photo_id = s.active().unwrap().active_layer.unwrap();
    let orig_outside = s.active().unwrap().doc.layer(photo_id).unwrap().surface().unwrap().pixel(OUTSIDE.0, OUTSIDE.1);
    let before_steps = s.active().unwrap().history.past_len();

    let r = s.execute("select.focusArea", json!({"output": "newLayerWithMask"})).unwrap();
    assert_eq!(r["output"], "newLayerWithMask");
    assert_eq!(r["selected"], false);
    let new_id = LayerId(r["layer"].as_u64().unwrap());
    let d = s.active().unwrap();
    assert_eq!(d.doc.layers.len(), 3);
    assert_eq!(d.active_layer, Some(new_id));
    let nl = d.doc.layer(new_id).unwrap();
    assert_eq!(nl.name, "Photo copy");
    assert_eq!(nl.surface().unwrap().pixel(OUTSIDE.0, OUTSIDE.1), orig_outside, "all pixels kept");
    let mask = nl.mask.as_ref().expect("layer mask attached");
    assert!(mask.value(INSIDE.0, INSIDE.1) > 0.5);
    assert!(mask.value(OUTSIDE.0, OUTSIDE.1) < 0.5);
    assert!(!d.doc.layer(photo_id).unwrap().visible, "source layer is hidden");
    assert!(d.doc.selection.is_none());
    assert_eq!(d.history.past_len(), before_steps + 1);
    assert_eq!(d.history.undo_label(), Some("Focus Area"));

    s.execute("edit.undo", json!({})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.doc.layers.len(), 2);
    assert_eq!(d.active_layer, Some(photo_id));
    assert!(d.doc.layer(photo_id).unwrap().visible);
}

#[test]
fn new_document_outputs_preserve_metadata_use_layer_1_and_leave_source_untouched() {
    let mut s = sharp_document("cmyk", 16);
    let fake_icc = std::sync::Arc::new(vec![0x11u8, 0x22, 0x33, 0x44]);
    s.edit("meta", |doc, _| {
        doc.resolution_dpi = 300.0;
        doc.icc_profile = Some(fake_icc.clone());
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();

    let src_doc = s.active().unwrap().doc.clone();
    let src_history = s.active().unwrap().history.entries();
    let src_outside = src_doc.layers[0].surface().unwrap().pixel(OUTSIDE.0, OUTSIDE.1);

    for (output, expected_name, with_mask) in [("newDocument", "Untitled-2", false), ("newDocumentWithMask", "Untitled-3", true)] {
        s.set_active(0);
        let r = s.execute("select.focusArea", json!({"output": output})).unwrap();
        assert_eq!(r["output"], output);
        assert_eq!(r["selected"], false);

        let result = s.active().unwrap();
        assert_eq!(result.doc.name, expected_name);
        assert!(result.is_dirty(), "{output}: new document counts as unsaved");
        assert_eq!(result.path, None);
        assert_eq!(result.doc.size, src_doc.size);
        assert_eq!(result.doc.mode, src_doc.mode);
        assert_eq!(result.doc.depth, src_doc.depth);
        assert_eq!(result.doc.resolution_dpi, 300.0);
        assert_eq!(result.doc.icc_profile.as_deref(), Some(fake_icc.as_ref()));
        assert!(result.doc.selection.is_none());
        assert_eq!(result.history.entries(), ["Focus Area"]);

        assert_eq!(result.doc.layers.len(), 1);
        let layer = &result.doc.layers[0];
        assert_eq!(layer.name, "Layer 1");
        let surf = layer.surface().unwrap();
        if with_mask {
            assert_eq!(surf.pixel(OUTSIDE.0, OUTSIDE.1), src_outside, "all pixels kept");
            let mask = layer.mask.as_ref().expect("layer mask attached");
            assert!(mask.value(INSIDE.0, INSIDE.1) > 0.5);
            assert!(mask.value(OUTSIDE.0, OUTSIDE.1) < 0.5);
        } else {
            assert!(layer.mask.is_none());
            assert!(surf.pixel(INSIDE.0, INSIDE.1)[surf.channels() - 1] > 0.5);
            assert_eq!(surf.pixel(OUTSIDE.0, OUTSIDE.1)[surf.channels() - 1], 0.0);
        }

        // Source document is completely untouched.
        assert!(std::sync::Arc::ptr_eq(&s.documents()[0].doc, &src_doc));
        assert_eq!(s.documents()[0].history.entries(), src_history);
    }
}

#[test]
fn nothing_found_is_a_no_op_for_every_output() {
    // 1. Flat uniform image (both with and without an existing selection).
    for with_selection in [false, true] {
        for output in ALL_OUTPUTS {
            let mut s = flat_document();
            if with_selection {
                s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
            }
            let doc_before = s.active().unwrap().doc.clone();
            let steps_before = s.active().unwrap().history.past_len();
            let docs_before = s.documents().len();

            let r = s.execute("select.focusArea", json!({"output": output})).unwrap();
            assert_eq!(r["changed"], false, "flat with_selection={with_selection} output={output}");
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc_before), "flat output={output}: doc changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps_before, "flat output={output}: history changed");
            assert_eq!(s.documents().len(), docs_before, "flat output={output}: doc count changed");
        }
    }

    // 2. Empty active pixel layer: without a selection for every output; with one only the four outputs that copy the
    // layer's pixels (selection and layerMask read the composite then).
    for with_selection in [false, true] {
        for output in ALL_OUTPUTS {
            if with_selection && matches!(output, "selection" | "layerMask") {
                continue;
            }
            let mut s = sharp_document("rgb", 8);
            s.execute("layer.new.layer", json!({})).unwrap();
            if with_selection {
                s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
            }
            let doc_before = s.active().unwrap().doc.clone();
            let steps_before = s.active().unwrap().history.past_len();
            let docs_before = s.documents().len();

            let r = s.execute("select.focusArea", json!({"output": output})).unwrap();
            assert_eq!(r["changed"], false, "empty layer with_selection={with_selection} output={output}");
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc_before), "empty layer output={output}: doc changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps_before, "empty layer output={output}: history changed");
            assert_eq!(s.documents().len(), docs_before, "empty layer output={output}: doc count changed");
        }
    }
}

#[test]
fn layers_without_pixels_copy_nothing_with_or_without_a_selection() {
    for with_selection in [false, true] {
        for output in ["newLayer", "newLayerWithMask", "newDocument", "newDocumentWithMask"] {
            let mut s = sharp_document("rgb", 8);
            s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
            if with_selection {
                s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
            }
            let doc_before = s.active().unwrap().doc.clone();
            let steps_before = s.active().unwrap().history.past_len();
            let docs_before = s.documents().len();

            let r = s.execute("select.focusArea", json!({"output": output})).unwrap();
            assert_eq!(r["changed"], false, "adjustment layer with_selection={with_selection} output={output}");
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc_before), "output={output}: doc changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps_before, "output={output}: history changed");
            assert_eq!(s.documents().len(), docs_before, "output={output}: doc count changed");
        }
    }
}

#[test]
fn no_active_layer_fails_for_layer_outputs_even_when_nothing_is_found() {
    let makers: [fn() -> Session; 2] = [flat_document, || sharp_document("rgb", 8)];
    for make in makers {
        for output in ["layerMask", "newLayer", "newLayerWithMask", "newDocument", "newDocumentWithMask"] {
            let mut s = make();
            s.execute("select.deselectLayers", json!({})).unwrap();
            assert!(s.active().unwrap().active_layer.is_none());
            let doc_before = s.active().unwrap().doc.clone();
            let steps_before = s.active().unwrap().history.past_len();
            let docs_before = s.documents().len();

            let err = s.execute("select.focusArea", json!({"output": output})).unwrap_err();
            assert!(err.to_string().contains("no active layer"), "output={output}: {err}");
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc_before), "output={output}: doc changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps_before, "output={output}: history changed");
            assert_eq!(s.documents().len(), docs_before, "output={output}: doc count changed");
        }
    }
}

#[test]
fn refine_edge_runs_a_non_string_output_with_its_default() {
    let mut s = sharp_document("rgb", 8);
    s.execute("select.rect", json!({"x": 80, "y": 40, "width": 80, "height": 80})).unwrap();
    for bad_value in [json!(42), json!(true)] {
        let r = s.execute("select.refineEdge", json!({"output": bad_value})).unwrap();
        assert_eq!(r["output"], "selection", "{bad_value}");
    }
}

#[test]
fn omitted_output_and_selection_modes_work_as_before() {
    let mut s = sharp_document("rgb", 8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 30})).unwrap();

    // Add mode combines existing corner selection with the found focus area.
    s.execute("select.focusArea", json!({"mode": "add"})).unwrap();
    let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(OUTSIDE.0, OUTSIDE.1, 0) > 0.5, "existing corner kept");
    assert!(sel.sample_channel(INSIDE.0, INSIDE.1, 0) > 0.5, "focus area added");

    // Subtract mode removes the focus area while keeping the corner.
    s.execute("select.focusArea", json!({"mode": "subtract"})).unwrap();
    let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(OUTSIDE.0, OUTSIDE.1, 0) > 0.5, "corner kept");
    assert!(sel.sample_channel(INSIDE.0, INSIDE.1, 0) < 0.5, "focus area subtracted");

    // "new" mode replaces with just the focus area.
    s.execute("select.focusArea", json!({"mode": "new"})).unwrap();
    let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(sel.sample_channel(OUTSIDE.0, OUTSIDE.1, 0) < 0.5, "corner replaced");
    assert!(sel.sample_channel(INSIDE.0, INSIDE.1, 0) > 0.5, "focus area selected");
}

#[test]
fn refine_edge_keeps_its_layer_and_history_names() {
    let mut s = sharp_document("rgb", 8);
    s.execute("layer.duplicate", json!({"name": "Subject"})).unwrap();
    s.execute("select.rect", json!({"x": 80, "y": 40, "width": 80, "height": 80})).unwrap();

    for output in ["newDocument", "newDocumentWithMask"] {
        s.set_active(0);
        s.execute("select.refineEdge", json!({"output": output})).unwrap();
        let result = s.active().unwrap();
        assert_eq!(result.doc.layers[0].name, "Subject", "Select and Mask keeps source layer name for {output}");
        assert_eq!(result.history.entries(), ["Select and Mask"], "Select and Mask keeps its history label for {output}");
    }

    s.set_active(0);
    s.execute("select.refineEdge", json!({"output": "newLayer"})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Select and Mask"));
}
