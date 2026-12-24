//! #26734: Vibrance takes its adjustment layer name only when recorded as a smart filter.

use photocraft_doc::LayerContent;
use serde_json::json;

#[test]
fn vibrance_history_distinguishes_a_smart_filter_from_a_pixel_edit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Paint", |doc, active| {
        let bounds = doc.bounds();
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(bounds, &[0.7, 0.3, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    let command = "image.adjustments.vibrance";
    let params = json!({"vibrance": 50, "saturation": -10});
    s.execute(command, params.clone()).unwrap();
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Vibrance"));

    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(command, params.clone()).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.history.entries().last().map(String::as_str), Some("Color and vibrance"));
    let LayerContent::Smart(sm) = &state.doc.layer(state.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    let [filter] = sm.smart_filters.as_slice() else { panic!("expected one smart filter") };
    assert_eq!(filter.command, command);
    assert_eq!(filter.params, params);
}
