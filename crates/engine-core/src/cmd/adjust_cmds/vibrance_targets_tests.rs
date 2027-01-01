use crate::Session;
use serde_json::{Value, json};

const VIBRANCE: &str = "image.adjustments.vibrance";

fn painted(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, active| {
        let bounds = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(bounds, &[0.65, 0.25, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn refused(s: &mut Session, params: Value, empty: bool) {
    let st = s.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    if !empty {
        assert!(!s.is_enabled_with(VIBRANCE, &params));
    }
    let error = s.execute(VIBRANCE, params).unwrap_err().to_string();
    assert!(error.contains("Vibrance") && error.contains(if empty { "empty" } else { "not currently available" }), "{error}");
    let st = s.active().unwrap();
    assert_eq!(*st.doc, *doc);
    assert_eq!(st.history.past_len(), steps);
}

#[test]
fn check_the_resolved_pixel_layer_and_both_ways_to_target_a_mask() {
    let mut s = painted(8);
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.setProps", json!({"visible":false})).unwrap();
    refused(&mut s, json!({"vibrance":40}), false);
    s.execute("layer.new.layer", json!({})).unwrap();
    refused(&mut s, json!({"layer":id, "vibrance":40}), false);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    refused(&mut s, json!({"target":"mask"}), false);
    s.execute("channel.target", json!({"channel":"mask"})).unwrap();
    assert!(!s.is_enabled(VIBRANCE));
    refused(&mut s, json!({}), false);
    s.execute("image.adjustments.invert", json!({})).unwrap();
}

#[test]
fn empty_layer_refusal_preserves_a_float_before_and_after_a_drop() {
    for mask in [false, true] {
        let mut s = painted(8);
        if mask {
            s.execute("layer.new.layer", json!({})).unwrap();
            refused(&mut s, json!({"vibrance":50}), true);
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        } else {
            // An opaque default extends to the canvas. Moving its entire contents out leaves the canvas empty.
            s.edit("Opaque default", |doc, active| {
                let bounds = doc.bounds();
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                *surface = photocraft_raster::Surface::with_default(surface.format(), &[1.0, 1.0, 1.0, 1.0]);
                surface.fill_rect(bounds, &[0.65, 0.25, 0.1, 1.0]);
                Ok(())
            })
            .unwrap();
        }
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", if mask { json!({"dx":1,"target":"mask"}) } else { json!({"dx":16}) }).unwrap();
        refused(&mut s, json!({"vibrance":50}), true);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    }
}

#[test]
fn transparency_lock_allows_selected_pixels_in_both_rgb_depths() {
    for depth in [8, 16] {
        let mut s = painted(depth);
        s.execute("layer.lockLayers", json!({"transparency":true})).unwrap();
        s.execute("select.rect", json!({"x":0,"y":0,"width":8,"height":16})).unwrap();
        let pixel = |s: &Session, x| {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, 3)
        };
        let before = pixel(&s, 2);
        assert!(s.is_enabled(VIBRANCE));
        s.execute(VIBRANCE, json!({"vibrance":50})).unwrap();
        assert_ne!(pixel(&s, 2), before);
        assert_eq!(pixel(&s, 12), before);
    }
}

#[test]
fn a_layer_the_document_lacks_is_reported_missing_not_as_no_active_layer() {
    let mut s = painted(8);
    let params = json!({"layer": 999_999, "vibrance": 40});
    assert!(s.is_enabled_with(VIBRANCE, &params), "the menu check leaves a missing layer to the run");
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(VIBRANCE, params).unwrap_err().to_string();
    assert!(!error.contains("not available") && !error.contains("no active layer"), "{error}");
    let st = s.active().unwrap();
    assert_eq!((*st.doc == *doc, st.history.past_len()), (true, steps));
}
