//! #25858, #26362: the engine and the shared Photo Filter editor each hold the preset colours, and the editor finds
//! the current preset by its colour, so the two lists have to agree.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::adjust_params::PHOTO_FILTERS;
use serde_json::json;

use super::{app_harness, layer};

/// A layer given a preset by its id shows that preset in the Properties panel's dropdown.
#[test]
fn the_dropdown_shows_every_preset_the_engine_applies_by_name() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    let id = layer(&h).0;
    let mut wrong = Vec::new();
    for (filter, label, _) in PHOTO_FILTERS {
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "filter": filter})).unwrap();
        h.run_steps(1);
        let shown = h.get_by_role_and_label(Role::ComboBox, "Filter:").accesskit_node().value();
        if shown.as_deref() != Some(*label) {
            wrong.push((*label, shown));
        }
    }
    assert!(wrong.is_empty(), "presets the dropdown does not show: {wrong:?}");
}
