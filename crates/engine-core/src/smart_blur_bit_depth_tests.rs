use crate::EngineError;
use serde_json::json;

#[test]
fn smart_blur_checks_the_current_pixel_depth_even_on_repeat() {
    const SMART: &str = "filter.blur.smartBlur";
    const LAST: &str = "filter.lastFilter";
    const GAUSSIAN: &str = "filter.blur.gaussianBlur";

    for depth in [16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute(SMART, json!({})).unwrap();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        for smart_object in [false, true] {
            if smart_object {
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
            let st = s.active().unwrap();
            let (doc, history) = (st.doc.clone(), st.history.past_len());
            for cmd in [SMART, LAST] {
                let reason = format!("not available in {depth}-bit documents");
                assert_eq!(s.disabled_reason(cmd), Some(reason.clone()), "{cmd} at {depth} bits");
                let err = s.execute(cmd, json!({})).unwrap_err();
                assert!(matches!(err, EngineError::Disabled(..)) && err.to_string().contains(&reason), "{err}");
                assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
                assert_eq!(s.active().unwrap().history.past_len(), history);
            }
        }
        s.execute(GAUSSIAN, json!({})).unwrap();
        s.execute(LAST, json!({})).unwrap();
        s.execute("channel.new", json!({"fill":"white"})).unwrap();
        s.execute(SMART, json!({})).unwrap();
        assert!(s.is_enabled(LAST));
        assert!(!s.is_enabled_with(SMART, &json!({"target":"pixels"})));
        s.execute("image.mode.bits8", json!({})).unwrap();
        assert!(s.is_enabled_with(SMART, &json!({"target":"pixels"})));

        // A shown filter mask is Smart Blur's target, and so Last Filter's when it repeats Smart Blur.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(GAUSSIAN, json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("setup", |doc, _| crate::smart_cmds::filter_mask_surface(doc, id).map(|_| ())).unwrap();
        s.execute("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
        s.execute(SMART, json!({})).unwrap();
        assert_eq!(s.disabled_reason(LAST), None, "{depth}-bit, filter mask shown");
        assert!(s.is_enabled(LAST));
        s.execute(LAST, json!({})).unwrap();
    }
}
