use photocraft_doc::{LayerContent, SmartFilter};
use serde_json::json;

const LENS: &str = "filter.blur.lensBlur";
const LAST: &str = "filter.lastFilter";

fn smart_session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn smart_filter_count(s: &crate::Session) -> usize {
    let d = s.active().unwrap();
    match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.len(),
        other => panic!("not smart: {}", other.kind_name()),
    }
}

#[test]
fn lens_blur_and_its_repeat_are_refused_on_a_smart_object() {
    let mut s = smart_session();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert!(s.is_enabled("filter.blur.gaussianBlur") && s.is_enabled(LAST), "other blurs stay smart filters");
    s.execute("filter.blur.boxBlur", json!({"radius": 2})).unwrap();
    assert_eq!(smart_filter_count(&s), 2);
    let past = s.active().unwrap().history.past_len();
    assert!(!s.is_enabled(LENS));
    let e = s.execute(LENS, json!({"radius": 4})).unwrap_err().to_string();
    assert!(e.contains("not available for smart objects"), "{e}");
    assert_eq!((smart_filter_count(&s), s.active().unwrap().history.past_len()), (2, past), "nothing was added");
    // Last Filter repeating Lens Blur on a smart object.
    let mut r = crate::session();
    r.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    r.execute(LENS, json!({"radius": 4})).unwrap();
    r.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(!r.is_enabled(LAST));
    let past = r.active().unwrap().history.past_len();
    assert!(r.execute(LAST, json!({})).is_err());
    assert_eq!((smart_filter_count(&r), r.active().unwrap().history.past_len()), (0, past));
}

#[test]
fn lens_blur_still_works_on_pixels_and_a_channel_and_a_stored_smart_filter_is_kept() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    assert!(s.is_enabled(LENS));
    s.execute(LENS, json!({"radius": 4})).unwrap();
    assert!(s.is_enabled(LAST));
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.edit("a file that holds a Lens Blur smart filter", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("smart") };
        sm.smart_filters.push(SmartFilter {
            command: LENS.into(),
            params: json!({"radius": 4}),
            blend: photocraft_color::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    assert_eq!(smart_filter_count(&s), 1);
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"radius": 8}})).unwrap();
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    s.execute("layer.smartFilter.delete", json!({"index": 0})).unwrap();
    assert_eq!(smart_filter_count(&s), 0);
    // A Quick Mask target keeps today's behaviour.
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(LENS));
}

#[test]
fn last_filter_repeats_lens_blur_on_a_smart_objects_targeted_layer_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute(LENS, json!({"radius": 4})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.is_enabled(LENS), "Lens Blur itself filters the mask");
    assert!(s.is_enabled(LAST), "and so does its repeat");
    let past = s.active().unwrap().history.past_len();
    s.execute(LAST, json!({})).unwrap();
    assert_eq!((smart_filter_count(&s), s.active().unwrap().history.past_len()), (0, past + 1), "the mask was filtered, no smart filter added");
}

/// A call that names a smart object while a pixel layer is active, or names the smart object's pixels while the
/// Channels panel targets an alpha channel, is refused too: no smart filter, no history state.
#[test]
fn a_call_addressing_a_smart_object_is_refused_whatever_is_active_or_targeted() {
    let mut s = smart_session();
    let smart = s.active().unwrap().active_layer.unwrap();
    let count = |s: &crate::Session| match &s.active().unwrap().doc.layer(smart).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters.len(),
        other => panic!("not smart: {}", other.kind_name()),
    };
    s.execute("layer.new.layer", json!({})).unwrap();
    let past = s.active().unwrap().history.past_len();
    let e = s.execute(LENS, json!({"radius": 4, "layer": smart.0})).unwrap_err().to_string();
    assert!(e.contains("not available for smart objects"), "named smart object: {e}");
    assert_eq!((count(&s), s.active().unwrap().history.past_len()), (0, past), "named smart object: nothing was added");

    s.execute("layer.select", json!({"layer": smart.0})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha"})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    assert!(s.is_enabled(LENS), "the targeted alpha channel takes Lens Blur");
    let past = s.active().unwrap().history.past_len();
    let e = s.execute(LENS, json!({"radius": 4, "target": "pixels"})).unwrap_err().to_string();
    assert!(e.contains("not available for smart objects"), "its pixels named: {e}");
    assert_eq!((count(&s), s.active().unwrap().history.past_len()), (0, past), "its pixels named: nothing was added");
}
