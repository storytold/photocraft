//! #20831: a pixel layer locked on its own (Lock All or lock pixels) takes no Content-Aware Fill at
//! all — Current Layer, New Layer and Duplicate Layer alike — as the reference application refuses
//! all three. The command stays available there and the run is what fails (#23469). A group's lock
//! keeps its own rule: only the new layer is refused there (#20789).

use super::*;

/// A 64 x 48 document with a striped Background and a selection over a red blob.
fn caf_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": 8, "background": "white"})).unwrap();
    s.edit("stripes", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for x in (0..64).step_by(8) {
            surf.fill_rect(Rect::new(x, 0, x + 3, 48), &[0.0, 0.0, 0.0, 1.0]);
        }
        surf.fill_rect(Rect::new(28, 18, 36, 28), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 26, "y": 16, "width": 12, "height": 14})).unwrap();
    s
}

fn fill(layer: LayerId, output: &str) -> Value {
    json!({"layer": layer.0, "output": output, "sampling": "rectangular", "margin": 8, "colorAdaptation": "none"})
}

#[test]
fn a_layer_locked_on_its_own_keeps_the_fill_available_and_takes_no_output() {
    for lock in ["all", "pixels"] {
        let mut s = caf_session();
        let layer = s.active().unwrap().active_layer.unwrap();
        // Set the lock directly: the Lock Layers dialog preserves the Background's locks (#30758).
        s.execute("layer.setProps", json!({"locks": {lock: true}})).unwrap();
        let locks = s.active().unwrap().doc.layer(layer).unwrap().locks;
        assert!(if lock == "all" { locks.all } else { locks.pixels });
        assert!(s.is_enabled("edit.contentAwareFill"), "{lock}: Content-Aware Fill stays available on a layer locked on its own");
        let before = s.active().unwrap().doc.clone();
        let (layers, past, revision) = {
            let st = s.active().unwrap();
            (st.doc.walk().len(), st.history.past_len(), st.revision)
        };
        for output in ["current", "new", "duplicate"] {
            let refusal = s.execute("edit.contentAwareFill", fill(layer, output)).unwrap_err().to_string();
            assert!(refusal.contains("locked"), "{lock} {output}: {refusal}");
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "{lock} {output}: the document changed");
            assert_eq!(
                (st.doc.walk().len(), st.history.past_len(), st.revision),
                (layers, past, revision),
                "{lock} {output}: a layer was added or a step recorded"
            );
        }
        // Unlocking the layer lets the fill run, to a new layer as before.
        s.execute("layer.setProps", json!({"locks": {lock: false}})).unwrap();
        s.execute("edit.contentAwareFill", fill(layer, "new")).unwrap();
        assert!(s.active().unwrap().doc.walk().len() > layers, "{lock}: the unlocked layer fills to a new layer");
    }
}

/// Lock pixels lets `select.float` run, so a refused fill must leave the piece floating: dropping it
/// would change the locked layer, move the selection and add a History step (#13169, #23469).
#[test]
fn a_refused_fill_on_a_locked_layer_leaves_a_floating_selection_floating() {
    let mut s = caf_session();
    // A locked Background takes no float; an ordinary layer does.
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();
    for output in ["current", "new", "duplicate"] {
        // As the workspace runs it, naming its layer, and on the active layer.
        for params in [fill(layer, output), json!({"output": output})] {
            let refusal = s.execute("edit.contentAwareFill", params).unwrap_err().to_string();
            assert!(refusal.contains("locked"), "{output}: {refusal}");
            let st = s.active().unwrap();
            assert!(st.floating.is_some(), "{output}: the piece dropped");
            assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "{output}: the document changed");
            assert_eq!(st.history.past_len(), past, "{output}: a step was recorded");
        }
    }
}

/// The refusal goes by the layer the command names, not the active one: with an unlocked layer's piece
/// floating, a fill of another, locked layer leaves that piece alone.
#[test]
fn a_refused_fill_of_a_named_locked_layer_leaves_the_active_layers_piece_floating() {
    let mut s = caf_session();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let locked = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    assert_ne!(s.active().unwrap().active_layer, Some(locked), "the copy is the active layer");
    s.edit("lock", |doc, _| {
        doc.layer_mut(locked).unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();
    for output in ["current", "new", "duplicate"] {
        let refusal = s.execute("edit.contentAwareFill", fill(locked, output)).unwrap_err().to_string();
        assert!(refusal.contains("locked"), "{output}: {refusal}");
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "{output}: the piece dropped");
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "{output}: the document changed");
        assert_eq!(st.history.past_len(), past, "{output}: a step was recorded");
    }
}
