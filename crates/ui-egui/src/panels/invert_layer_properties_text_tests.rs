use serde_json::json;

use super::{app_harness, layer};
use egui_kittest::kittest::Queryable;

/// #25677: a new Invert adjustment keeps its Properties page even when its path has a vector mask.
#[test]
fn a_new_invert_adjustment_shows_its_properties_before_an_explicit_mask_target() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.properties_layer = Some(id.0);
    h.state_mut().ui.vector_mask_target = true;
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "new Invert shows its Adjustment page");

    h.state_mut().ui.properties_layer = None;
    h.state_mut().ui.vector_mask_target = true;
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "an explicitly targeted vector mask keeps its controls");
}
