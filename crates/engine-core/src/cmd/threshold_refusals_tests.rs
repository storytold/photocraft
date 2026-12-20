//! Image › Adjustments › Threshold checks availability separately from empty pixels (#26665).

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
