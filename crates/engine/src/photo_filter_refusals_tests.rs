use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::{Value, json};

const PHOTO: &str = "image.adjustments.photoFilter";

fn document(mode: &str, depth: u32) -> Session {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

fn refused(s: &mut Session, params: Value) {
    let st = s.active().unwrap();
    let (before, steps) = (st.doc.clone(), st.history.past_len());
    assert!(!s.is_enabled_with(PHOTO, &params), "{:?} {params}", before.mode);
    assert!(s.execute(PHOTO, params).is_err());
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps);
    assert_eq!(*st.doc, *before);
}

#[test]
fn unavailable_modes_refuse_photo_filter() {
    for (mode, depth) in [("grayscale", 8), ("grayscale", 16), ("bitmap", 1)] {
        refused(&mut document(mode, depth), json!({}));
    }
    for mode in ["indexedColor", "multichannel"] {
        let mut s = document("rgb", 8);
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        refused(&mut s, json!({}));
    }
}

#[test]
fn photo_filter_applies_to_32_bit_grayscale() {
    let mut s = document("grayscale", 32);
    let layer = s.active().unwrap().active_layer.unwrap();
    let pixel = |s: &Session| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 1, 1))[0];
    let before = pixel(&s);
    let steps = s.active().unwrap().history.past_len();
    assert!(s.is_enabled(PHOTO));
    s.execute(PHOTO, json!({"color": "#ff0000", "density": 100, "preserveLuminosity": false})).unwrap();
    assert!(pixel(&s) < before);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn photo_filter_checks_the_resolved_layer_and_selection() {
    let mut s = document("rgb", 8);
    let bg = s.active().unwrap().active_layer.unwrap().0;
    let top = s.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute(PHOTO, json!({})).unwrap_err().to_string();
    assert!(error.contains("Photo Filter") && error.contains("empty"), "{error}");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    s.execute("edit.fill", json!({"color": "#804020"})).unwrap();
    s.execute("layer.select", json!({"layer": bg, "mode": "add"})).unwrap();
    refused(&mut s, json!({}));
    s.execute("layer.select", json!({"layer": top})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    refused(&mut s, json!({}));
    s.execute(PHOTO, json!({"layer": bg})).unwrap();
    s.execute("layer.select", json!({"layer": bg})).unwrap();
    refused(&mut s, json!({"layer": top}));
}

#[test]
fn photo_filter_refuses_an_explicit_or_selected_mask_but_invert_still_runs() {
    let mut s = document("rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    refused(&mut s, json!({"target": "mask"}));
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    refused(&mut s, json!({}));
    s.execute("image.adjustments.invert", json!({})).unwrap();
}

#[test]
fn photo_filter_keeps_supported_modes_and_smart_filters() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 8)] {
        let mut s = document(mode, depth);
        let steps = s.active().unwrap().history.past_len();
        s.execute(PHOTO, json!({"density": 40})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    }
    let mut s = document("rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#804020"})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 2, "width": 4, "height": 5})).unwrap();
    s.execute(PHOTO, json!({"density": 50})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(PHOTO, json!({"density": 35})).unwrap();
    let st = s.active().unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    assert!(sm.smart_filters.iter().any(|f| f.command == PHOTO));
}

#[test]
fn photo_filter_refuses_pixel_locks_and_leaves_a_floating_mask_in_place() {
    for locks in [json!({"pixels": true}), json!({"all": true})] {
        let mut s = document("rgb", 8);
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": "#804020"})).unwrap();
        s.execute("layer.setProps", json!({"locks": locks})).unwrap();
        refused(&mut s, json!({}));
    }

    let mut s = document("rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 2, "width": 4, "height": 5})).unwrap();
    s.execute("select.float", json!({"dx": 2, "target": "mask"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute(PHOTO, json!({})).unwrap_err().to_string().contains("empty"));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(photocraft_engine::float_cmds::floating(s.active().unwrap()).is_some());
}
