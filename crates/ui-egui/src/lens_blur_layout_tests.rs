//! Lens Blur groups the same command inputs by their purpose (#30693).

use egui::{
    Key,
    accesskit::{Role, Toggled},
};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn lens_blur_groups_and_distribution_follow_the_form_order() {
    let mut app = app();
    app.run("file.new", json!({"width":16, "height":16})).unwrap();
    let mut h = harness(app);
    crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
    let command = "filter.blur.lensBlur";
    let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
    // With a depth source, the focal distance and Invert rows take part in the tab order.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "depthMap", json!("transparency")).unwrap();
    h.run_steps(4);
    for (heading, role, field) in [
        ("Depth Map", Role::ComboBox, "Source"),
        ("Iris", Role::ComboBox, "Shape"),
        ("Specular Highlights", Role::SpinButton, "Brightness"),
        ("Noise", Role::SpinButton, "Amount"),
    ] {
        h.get_by_role_and_label(Role::Group, heading).get_by_role_and_label(role, field);
    }
    let group = h.get_by_role_and_label(Role::RadioGroup, "Distribution");
    assert_eq!(group.get_by_role_and_label(Role::RadioButton, "Uniform").accesskit_node().toggled(), Some(Toggled::True));
    let mut order = Vec::new();
    for _ in 0..28 {
        for role in [Role::SpinButton, Role::ComboBox, Role::CheckBox, Role::RadioButton] {
            for node in h.query_all_by_role(role).filter(|n| n.is_focused()) {
                order.push(node.accesskit_node().label().unwrap().to_owned());
            }
        }
        if order.last().is_some_and(|s| s == "Uniform") {
            break;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert_eq!(order, ["Blur Focal Distance", "Invert", "Shape", "Radius", "Blade Curvature", "Rotation", "Brightness", "Threshold", "Amount", "Uniform"]);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(2);
    let params = crate::filter_dialog::command_params(command, fields(h.state(), id));
    assert_eq!(params["distribution"], "gaussian");
}
