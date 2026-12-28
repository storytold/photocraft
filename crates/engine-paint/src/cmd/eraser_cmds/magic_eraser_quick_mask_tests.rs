//! #31477: in Quick Mask the Magic Eraser is refused before it changes anything; it used to erase the layer behind
//! the mask. The same for a layer mask and a saved alpha channel (#34062).

use super::*;

/// A pixel layer filled red, a selection on part of it, in Quick Mask.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#c81e28"})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 20, "height": 20, "antiAlias": false})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s
}

#[test]
fn quick_mask_refuses_the_click_and_changes_nothing() {
    for depth in [8, 16, 32] {
        for target in [None, Some("quickMask")] {
            let mut s = session(depth);
            let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
            let mut p = json!({"x": 4, "y": 4});
            if let Some(t) = target {
                p["target"] = json!(t);
            }
            let err = s.execute("paint.magicEraser", p).unwrap_err().to_string();
            assert_eq!(err, MAGIC_ERASER_QUICK_MASK_ERROR, "{depth}-bit, target {target:?}");
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{depth}-bit, target {target:?}: the layer and the mask are untouched");
            assert_eq!(st.history.past_len(), steps, "{depth}-bit, target {target:?}: no History step");
        }
    }
}

#[test]
fn leaving_quick_mask_or_naming_the_pixels_erases() {
    let mut named = session(8);
    named.execute("paint.magicEraser", json!({"x": 4, "y": 4, "target": "pixels"})).unwrap();
    let mut left = session(8);
    left.execute("select.editInQuickMaskMode", json!({})).unwrap();
    left.execute("select.deselect", json!({})).unwrap();
    left.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap();
    for s in [named, left] {
        let st = s.active().unwrap();
        assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[3], 0.0);
    }
}

/// #34062: the targeted mask or channel refuses the click; naming the pixels still erases.
#[test]
fn a_layer_mask_or_alpha_channel_target_changes_nothing() {
    for (target, want) in [("mask", MAGIC_ERASER_MASK_ERROR), ("alpha", MAGIC_ERASER_ALPHA_ERROR)] {
        let mut s = session(8);
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.new", json!({"name": "A1"})).unwrap();
        s.execute("channel.target", json!({"channel": if target == "mask" { json!("mask") } else { json!({"alpha": 0}) }})).unwrap();
        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        assert_eq!(s.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap_err().to_string(), want, "{target}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{target}: layer, mask and channel are untouched");
        assert_eq!(st.history.past_len(), steps, "{target}: no History step");
        s.execute("paint.magicEraser", json!({"x": 4, "y": 4, "target": "pixels"})).unwrap();
        assert_eq!(alpha(&s), 0.0, "{target}: the named pixels are erased");
    }
}

/// The active layer's alpha where the tests click.
fn alpha(s: &Session) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[3]
}

/// The panel's mask target belongs to the active layer, so a call that names another layer erases that one; a mask
/// named on a layer that has none is refused instead of erasing the pixels.
#[test]
fn a_mask_target_is_judged_on_the_layer_it_belongs_to() {
    let mut s = session(8);
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    assert_eq!(s.execute("paint.magicEraser", json!({"x": 4, "y": 4, "target": "mask"})).unwrap_err().to_string(), MISSING_LAYER_MASK);
    assert_eq!(alpha(&s), 1.0, "no mask: the pixels are untouched");

    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let below = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    s.execute("paint.magicEraser", json!({"x": 4, "y": 4, "layer": below.0})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(below).unwrap().surface().unwrap().rgba(4, 4)[3], 0.0, "the named layer is erased");
}

/// Not measured, so as before: a spot channel, which is how a Multichannel document's inks are stored too, is no alpha
/// channel, and the layer is erased.
#[test]
fn a_spot_channel_target_still_erases_the_layer() {
    let mut s = session(8);
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink"})).unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
    s.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap();
    assert_eq!(alpha(&s), 0.0);
}

/// The inks of a Multichannel document get no alpha channel alert, all targeted (the canvas names the first ink then) or
/// one of them.
#[test]
fn multichannel_inks_are_not_refused_as_alpha_channels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.channels.is_empty());
    for p in [json!({}), json!({"target": {"channel": 0}})] {
        assert_eq!(magic_eraser_press_refusal(&s, &p), None, "every ink, {p}");
    }
    s.execute("channel.target", json!({"channel": {"alpha": 1}})).unwrap();
    assert_eq!(magic_eraser_press_refusal(&s, &json!({})), None, "one ink");
}
