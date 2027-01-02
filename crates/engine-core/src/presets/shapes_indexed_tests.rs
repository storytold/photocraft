//! Placing a shape cannot create another layer in an Indexed Color document (#31960).

use serde_json::json;

#[test]
fn indexed_color_refuses_shape_placement_before_editing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "#ff0000"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_refused(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    assert_refused(&mut s);
    assert!(s.active().unwrap().floating.is_some(), "a refused placement must not drop the selection");
}

fn assert_refused(s: &mut crate::Session) {
    let before = s.active().unwrap();
    let history = before.history.past_len();
    let layer = before.active_layer;
    let error = s.execute("shape.presets.place", json!({"preset": "Heart"})).unwrap_err();
    assert!(error.to_string().contains("Indexed Color"), "{error}");
    let after = s.active().unwrap();
    assert_eq!(after.history.past_len(), history);
    assert_eq!(after.active_layer, layer);
    assert_eq!(after.doc.layers.len(), 1);
}
