//! Image › Adjustments › Threshold checks availability separately from empty pixels (#26665).

use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Session};
use serde_json::json;

const THRESHOLD: &str = "image.adjustments.threshold";

fn painted(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("Paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[0.125, 0.125, 0.125, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn pixel(s: &Session) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(1, 1)
}

#[test]
fn depth_32_and_hidden_pixels_disable_threshold_without_an_edit() {
    let mut hidden = painted(8);
    hidden.execute("layer.setProps", json!({"visible": false})).unwrap();
    for mut s in [painted(32), hidden] {
        let before = (steps(&s), pixel(&s));
        assert!(!s.is_enabled(THRESHOLD));
        assert!(matches!(s.execute(THRESHOLD, json!({})), Err(EngineError::Disabled(..))));
        assert_eq!((steps(&s), pixel(&s)), before);
    }
}

#[test]
fn bitmap_keeps_its_existing_refusal() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
    s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    let before = steps(&s);
    assert!(!s.is_enabled(THRESHOLD));
    assert!(matches!(s.execute(THRESHOLD, json!({})), Err(EngineError::Disabled(..))));
    assert_eq!(steps(&s), before);
}

#[test]
fn an_empty_layer_stays_enabled_but_refuses_apply_without_history() {
    let mut s = painted(8);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let before = steps(&s);
    assert!(s.is_enabled(THRESHOLD));
    let err = s.execute(THRESHOLD, json!({})).unwrap_err();
    assert_eq!(err.to_string(), "Could not complete the Threshold command because the active layer is empty.");
    assert_eq!(steps(&s), before);
}

#[test]
fn supported_depths_and_locks_allow_threshold_on_pixels() {
    for (depth, locks) in [(8, json!({"transparency": true})), (16, json!({"position": true}))] {
        let mut s = painted(depth);
        s.execute("layer.setProps", json!({"locks": locks})).unwrap();
        let before = steps(&s);
        s.execute(THRESHOLD, json!({"level": 128})).unwrap();
        assert_eq!(steps(&s), before + 1);
        assert_eq!(pixel(&s), [0.0, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn supported_color_modes_still_accept_threshold() {
    for mode in ["grayscale", "cmyk", "lab", "indexedColor"] {
        let mut s = painted(8);
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        let before = steps(&s);
        s.execute(THRESHOLD, json!({})).unwrap_or_else(|e| panic!("{mode}: {e}"));
        assert_eq!(steps(&s), before + 1, "{mode}");
    }
}

#[test]
fn threshold_on_a_smart_object_adds_a_smart_filter() {
    let mut s = painted(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(THRESHOLD, json!({})).unwrap();
    let d = s.active().unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].command, THRESHOLD);
}

/// The call's own `"target"` decides, not the Channels panel's: the pixels of a hidden layer are
/// refused while an alpha channel is targeted.
#[test]
fn naming_the_pixels_of_a_hidden_layer_is_refused_while_a_channel_is_targeted() {
    let mut s = painted(8);
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Alpha(0);
    assert!(s.is_enabled(THRESHOLD), "the channel itself: {:?}", s.disabled_reason(THRESHOLD));
    assert!(!s.is_enabled_with(THRESHOLD, &json!({"target": "pixels"})), "the hidden pixels");
    let before = (steps(&s), pixel(&s));
    assert!(matches!(s.execute(THRESHOLD, json!({"target": "pixels"})), Err(EngineError::Disabled(..))));
    assert_eq!((steps(&s), pixel(&s)), before);
}

/// Masks and channels were not measured, so they keep working at 32 bits and on a hidden layer.
#[test]
fn masks_and_channels_keep_working() {
    for (depth, visible) in [(32, true), (8, false)] {
        for target in [ChannelTarget::LayerMask, ChannelTarget::Alpha(0), ChannelTarget::Color(0)] {
            let mut s = painted(depth);
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("channel.new", json!({"fill": "white"})).unwrap();
            s.execute("layer.setProps", json!({"visible": visible})).unwrap();
            s.active_mut().unwrap().channel_view.target = target;
            let before = steps(&s);
            assert!(s.is_enabled(THRESHOLD), "{target:?} @{depth}: {:?}", s.disabled_reason(THRESHOLD));
            s.execute(THRESHOLD, json!({"level": 128})).unwrap_or_else(|e| panic!("{target:?} @{depth}: {e}"));
            assert_eq!(steps(&s), before + 1, "{target:?} @{depth}");
        }
    }
}

/// A channel the call names is judged as itself while the Channels panel is on the composite, whose
/// pixels are refused.
#[test]
fn naming_a_channel_works_while_the_composite_is_refused() {
    for (depth, visible) in [(32, true), (8, false)] {
        for target in [json!({"channel": 0}), json!({"colors": [0]}), json!("mask")] {
            let mut s = painted(depth);
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("channel.new", json!({"fill": "white"})).unwrap();
            s.execute("layer.setProps", json!({"visible": visible})).unwrap();
            s.active_mut().unwrap().channel_view.target = ChannelTarget::Composite;
            let before = steps(&s);
            assert!(!s.is_enabled(THRESHOLD), "the composite @{depth}");
            s.execute(THRESHOLD, json!({"level": 128, "target": target})).unwrap_or_else(|e| panic!("{target} @{depth}: {e}"));
            assert_eq!(steps(&s), before + 1, "{target} @{depth}");
        }
    }
}

/// The empty-layer refusal comes before a floating piece drops: dropping it would move the
/// selection and add a history state for a command that then does nothing.
#[test]
fn an_empty_layer_refusal_leaves_a_floating_selection_floating() {
    let mut s = painted(8);
    s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 4, "height": 4})).unwrap();
    // The piece is the layer's mask: `select.float` refuses transparent pixels.
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let before = steps(&s);
    assert!(s.execute(THRESHOLD, json!({})).is_err());
    assert_eq!(steps(&s), before, "no history state");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

fn selected(s: &Session) -> Vec<f32> {
    let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
    (0..8).flat_map(|y| (0..8).map(move |x| (x, y))).map(|(x, y)| sel.rgba(x, y)[0]).collect()
}

/// The layer passes admission, then loses all its visible pixels when the piece drops off canvas (#34355).
#[test]
fn a_refusal_after_the_drop_restores_the_floating_piece() {
    for start_job in [false, true] {
        let mut s = painted(8);
        // With an opaque default, emptiness is judged inside the canvas even when the piece lands outside it.
        s.edit("opaque default, painted over", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            *surf = photocraft_raster::Surface::with_default(surf.format(), &[1.0, 1.0, 1.0, 1.0]);
            surf.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx": 16})).unwrap();
        let (before, layer_pixel, selection) = (steps(&s), pixel(&s), selected(&s));
        let err = if start_job { s.start(THRESHOLD, json!({})).err() } else { s.execute(THRESHOLD, json!({})).err() }.expect("empty layer is refused");
        assert_eq!(err.to_string(), "Could not complete the Threshold command because the active layer is empty.");
        assert_eq!(steps(&s), before, "no Move history state");
        assert_eq!(pixel(&s), layer_pixel, "the layer is unchanged");
        assert_eq!(selected(&s), selection, "the selection has not moved");
        assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (16, 0), "the piece still floats off canvas");
    }
}
