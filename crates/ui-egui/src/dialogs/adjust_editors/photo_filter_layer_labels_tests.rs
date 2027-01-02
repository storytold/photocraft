//! #25844: a Photo Filter layer's Properties names its controls "Filter:", "Color:" and "Density:", and the Color
//! Picker its swatch opens is titled "Color Picker (Photo Filter Color)", as in the reference application.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::{app_harness, open_picker};

#[test]
fn photo_filter_properties_captions_end_in_a_colon_and_its_picker_names_the_adjustment() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    for (role, label) in [(Role::RadioButton, "Filter:"), (Role::ComboBox, "Filter:"), (Role::RadioButton, "Color:"), (Role::SpinButton, "Density:")] {
        assert!(
            h.query_all_by_role(role).any(|node| node.accesskit_node().label().as_deref() == Some(label)),
            "the Properties panel has a {role:?} named {label}"
        );
    }

    h.get_by_role_and_label(Role::RadioButton, "Color:").click();
    h.run_steps(3);
    open_picker(&mut h, "Photo Filter Color");
    assert!(h.query_all_by_label("Color Picker (Photo Filter Color)").next().is_some(), "the picker is titled after the adjustment");
}
