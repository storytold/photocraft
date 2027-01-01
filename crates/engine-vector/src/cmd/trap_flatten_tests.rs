//! Trap flattens a CMYK document before it traps (#26677): silently while one layer shows, and
//! only with `flatten: true` when several do.

use photocraft_engine_core::error::AutomationErrorCode;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::tests::paint_halves;
use super::{Layers, layers};

const W: i32 = 12;

/// A 12 x 4 CMYK document whose Background is white.
fn new_doc() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": 4, "mode": "cmyk"})).unwrap();
    s
}

/// A document whose only layer is an ordinary one: cyan | magenta halves in columns 0..8,
/// transparent in columns 8..12.
fn lone_layer() -> crate::Session {
    let mut s = new_doc();
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_halves(&mut s);
    s.execute("layer.delete", json!({"layer": background.0})).unwrap();
    assert!(s.active().unwrap().doc.background().is_none(), "the only layer is not a Background");
    s
}

/// The active layer over the canvas, one `Vec` per pixel: the four inks, then alpha when it has one.
fn pixels(s: &crate::Session) -> Vec<Vec<f32>> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.read_region(Rect::new(0, 0, W, 4)).chunks(surface.channels()).map(<[f32]>::to_vec).collect()
}

/// What the reference application leaves: Layer › Flatten Image, then Trap on the Background.
fn flattened_then_trapped(mut s: crate::Session, width: u32) -> Vec<Vec<f32>> {
    s.execute("layer.flattenImage", json!({})).unwrap();
    assert_eq!(layers(&s.active().unwrap().doc), Layers::InPlace, "a lone Background is trapped where it is");
    s.execute("image.trap", json!({"width": width})).unwrap();
    pixels(&s)
}

/// Runs Trap and checks what every flattening run leaves: one Background, one "Trap" step, and
/// the pixels of Flatten Image followed by Trap.
fn trap_flattens(build: fn() -> crate::Session, params: Value, what: &str) -> crate::Session {
    let mut s = build();
    let steps = s.active().unwrap().history.past_len();
    let reply = s.execute("image.trap", params).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(reply["flattened"], true, "{what}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.len(), 1, "{what}: one layer is left");
    let background = st.doc.background().unwrap_or_else(|| panic!("{what}: the layer left is a Background"));
    assert_eq!(st.active_layer, Some(background.id), "{what}");
    assert_eq!(st.history.past_len(), steps + 1, "{what}: one history step");
    assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("Trap"), "{what}");
    assert_eq!(pixels(&s), flattened_then_trapped(build(), 2), "{what}: Flatten Image, then Trap");
    s
}

fn two_visible_layers() -> crate::Session {
    let mut s = new_doc();
    paint_halves(&mut s);
    // The second visible layer is empty, as in the measurement.
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

#[test]
fn several_visible_layers_are_cancelled_until_flatten_is_allowed() {
    let mut s = two_visible_layers();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    for params in [json!({"width": 2}), json!({"width": 2, "flatten": false})] {
        let error = s.execute("image.trap", params).unwrap_err();
        assert_eq!(error.automation_code(), AutomationErrorCode::Cancelled, "{error}");
        let st = s.active().unwrap();
        assert_eq!(*st.doc, *before, "a cancelled Trap changes nothing");
        assert_eq!(st.history.past_len(), steps);
    }

    let s = trap_flattens(two_visible_layers, json!({"width": 2, "flatten": true}), "two visible layers");
    let trapped = pixels(&s);
    // The Background's cyan | magenta edge, which the empty active layer used to hide from Trap.
    assert!(trapped[3][1] > 0.0 || trapped[4][0] > 0.0, "the Background's edge is trapped: {:?} {:?}", trapped[3], trapped[4]);
}

#[test]
fn a_single_layer_is_flattened_without_asking() {
    let s = trap_flattens(lone_layer, json!({"width": 2}), "a lone layer");
    let trapped = pixels(&s);
    assert!(trapped[3][1] > 0.0 || trapped[4][0] > 0.0, "the layer's edge is trapped");
    // The transparent columns became white paper, and no ink was spread onto them.
    for (x, px) in trapped.iter().enumerate().take(W as usize).skip(8) {
        assert!(px[..4].iter().all(|&ink| ink == 0.0), "column {x} holds no ink: {px:?}");
        assert!(px[4..].iter().all(|&alpha| alpha == 1.0), "column {x} is opaque paper: {px:?}");
    }
}

#[test]
fn a_fully_locked_single_layer_is_flattened_and_loses_its_lock() {
    fn locked() -> crate::Session {
        let mut s = lone_layer();
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        let st = s.active().unwrap();
        assert!(st.doc.effective_locks(st.active_layer.unwrap()).all);
        s
    }
    let s = trap_flattens(locked, json!({"width": 2}), "a locked lone layer");
    let st = s.active().unwrap();
    let locks = st.doc.effective_locks(st.active_layer.unwrap());
    assert!(!locks.all && !locks.pixels, "the lock is gone: {locks:?}");
}

#[test]
fn a_half_opaque_single_layer_is_flattened_over_white() {
    fn half() -> crate::Session {
        let mut s = lone_layer();
        s.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
        s
    }
    let s = trap_flattens(half, json!({"width": 2}), "a lone layer at 50 %");
    let st = s.active().unwrap();
    assert_eq!(st.doc.background().unwrap().opacity, 1.0);
    let cyan = pixels(&s)[0][0];
    assert!(cyan > 0.0 && cyan < 1.0, "half the cyan over white paper: {cyan}");
}

#[test]
fn an_empty_group_or_hidden_empty_layer_beside_the_background_is_dropped() {
    fn with_group() -> crate::Session {
        let mut s = new_doc();
        paint_halves(&mut s);
        s.execute("layer.new.group", json!({})).unwrap();
        s
    }
    fn with_hidden_layer() -> crate::Session {
        let mut s = new_doc();
        paint_halves(&mut s);
        s.execute("layer.new.layer", json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
        s
    }
    trap_flattens(with_group, json!({"width": 2}), "Background and an empty group");
    trap_flattens(with_hidden_layer, json!({"width": 2}), "Background and a hidden empty layer");
}

#[test]
fn unmeasured_stacks_are_trapped_in_place_as_before() {
    // A blend mode on a shown layer, and a hidden layer with pixels beside the single shown one.
    let mut multiply = new_doc();
    multiply.execute("layer.new.layer", json!({})).unwrap();
    paint_halves(&mut multiply);
    multiply.execute("layer.setProps", json!({"blend": "multiply"})).unwrap();

    let mut hidden_pixels = new_doc();
    let background = hidden_pixels.active().unwrap().active_layer.unwrap();
    hidden_pixels.execute("layer.new.layer", json!({})).unwrap();
    paint_halves(&mut hidden_pixels);
    let top = hidden_pixels.active().unwrap().active_layer.unwrap();
    hidden_pixels.execute("layer.hideLayers", json!({"layer": top.0})).unwrap();
    hidden_pixels.execute("layer.select", json!({"layer": background.0})).unwrap();

    for (mut s, what) in [(multiply, "a Multiply layer"), (hidden_pixels, "a hidden layer with pixels")] {
        assert_eq!(layers(&s.active().unwrap().doc), Layers::InPlace, "{what}");
        let reply = s.execute("image.trap", json!({"width": 2, "flatten": true})).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(reply["flattened"], false, "{what}");
        assert_eq!(s.active().unwrap().doc.layers.len(), 2, "{what}: both layers are kept");
    }

    // A lone layer with a mask keeps the locked-layer refusal of #5623.
    let mut masked = lone_layer();
    masked.execute("layer.layerMask.revealAll", json!({})).unwrap();
    masked.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(masked.execute("image.trap", json!({"width": 2})).is_err());
    assert_eq!(masked.active().unwrap().doc.layers.len(), 1);
    assert!(masked.active().unwrap().doc.background().is_none());
}

#[test]
fn a_cancelled_trap_leaves_a_floating_selection_floating() {
    let mut s = new_doc();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_halves(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert_eq!(layers(&s.active().unwrap().doc), Layers::AskFlatten);
    let st = s.active().unwrap();
    let (before, steps) = (st.doc.clone(), st.history.past_len());
    let error = s.execute("image.trap", json!({"width": 2})).unwrap_err();
    assert_eq!(error.automation_code(), AutomationErrorCode::Cancelled, "{error}");
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece still floats");
    assert_eq!(*st.doc, *before, "the document is as it was");
    assert_eq!(st.history.past_len(), steps, "no Move step was added");
}

#[test]
fn a_zero_width_trap_leaves_a_floating_selection_floating() {
    let float = || {
        let mut s = new_doc();
        s.execute("layer.new.layer", json!({})).unwrap();
        paint_halves(&mut s);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 1})).unwrap();
        s
    };
    let mut s = float();
    let st = s.active().unwrap();
    let (before, steps) = (st.doc.clone(), st.history.past_len());
    let error = s.execute("image.trap", json!({"width": 0.4, "flatten": true})).unwrap_err();
    assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece still floats");
    assert_eq!(*st.doc, *before, "the document is as it was");
    assert_eq!(st.history.past_len(), steps, "no Move step was added");

    // 0.5 rounds to 1 px: that is a valid width.
    float().execute("image.trap", json!({"width": 0.5, "flatten": true})).unwrap();
}

/// A hidden empty layer whose mask came from a selection, with the Background selected.
fn hidden_layer_with_mask() -> crate::Session {
    let mut s = new_doc();
    paint_halves(&mut s);
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let top = s.active().unwrap().active_layer.unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 2})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": top.0})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s
}

#[test]
fn a_mask_on_a_hidden_empty_layer_keeps_the_stack_in_place() {
    let mut s = hidden_layer_with_mask();
    assert!(s.active().unwrap().doc.layers.iter().any(|l| l.mask.is_some() && !l.visible));
    assert_eq!(layers(&s.active().unwrap().doc), Layers::InPlace);
    let reply = s.execute("image.trap", json!({"width": 2})).unwrap();
    assert_eq!(reply["flattened"], false);
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.len(), 2, "the hidden layer and its mask are kept");
    assert!(st.doc.layers.iter().any(|l| l.mask.is_some()));
}

#[test]
fn a_mask_on_a_hidden_empty_group_keeps_the_stack_in_place() {
    let mut s = new_doc();
    paint_halves(&mut s);
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.group", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 2})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("layer.hideLayers", json!({"layer": group.0})).unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    assert!(s.active().unwrap().doc.layer(group).unwrap().mask.is_some());
    assert_eq!(layers(&s.active().unwrap().doc), Layers::InPlace);
}

#[test]
fn a_width_that_rounds_to_zero_changes_nothing() {
    for (build, params) in [
        (lone_layer as fn() -> crate::Session, json!({"width": 0.4})),
        (two_visible_layers, json!({"width": 0.4, "flatten": true})),
        (new_doc, json!({"width": 0})),
    ] {
        let mut s = build();
        let st = s.active().unwrap();
        let (before, steps) = (st.doc.clone(), st.history.past_len());
        let error = s.execute("image.trap", params.clone()).unwrap_err();
        assert!(!matches!(error, crate::EngineError::Automation { .. }), "{params}: refused for its width, not cancelled: {error}");
        let st = s.active().unwrap();
        assert_eq!(*st.doc, *before, "{params}: layers and pixels are as they were");
        assert_eq!(st.history.past_len(), steps, "{params}: no history step");
    }
}
