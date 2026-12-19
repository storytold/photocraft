//! Levels checks the addressed pixels, independently of the active layer (#25749).

use serde_json::json;

const LEVELS: &str = "image.adjustments.levels";

#[test]
fn hidden_pixels_are_refused_whether_active_or_named() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, active| {
        let area = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(area, &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    let hidden = s.active().unwrap().active_layer.unwrap();
    let visible = s.active().unwrap().doc.layers[0].id;
    assert!(!s.is_enabled(LEVELS));
    assert!(s.disabled_reason_with(LEVELS, &json!({"layer": visible.0})).is_none());
    assert!(s.is_enabled_with(LEVELS, &json!({"target": {"color": 0}})));
    for params in [json!({"gamma": 2}), json!({"gamma": 2, "layer": hidden.0})] {
        if params.get("layer").is_some() {
            s.execute("layer.select", json!({"layer": visible.0})).unwrap();
        }
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let error = s.execute(LEVELS, params).unwrap_err();
        assert!(matches!(error, crate::EngineError::Disabled(_, ref reason) if reason.contains("Levels")), "{error}");
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn an_empty_layer_refuses_levels_but_its_mask_can_still_be_adjusted() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled(LEVELS));
    let before = s.active().unwrap().history.past_len();
    let error = s.execute(LEVELS, json!({"inBlack": 64})).unwrap_err().to_string();
    assert!(error.contains("Levels") && error.contains("empty"), "{error}");
    assert_eq!(s.active().unwrap().history.past_len(), before);

    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(LEVELS, json!({"target": "mask", "outWhite": 64})).unwrap();
    let d = s.active().unwrap();
    let mask = d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert!(mask.surface.sample_channel(1, 1, 0) < 0.5);
}
