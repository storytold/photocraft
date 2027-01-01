//! HSB/HSL displays the same options in each group but has distinct defaults (#30241).

use egui::{
    Key,
    accesskit::{Role, Toggled},
};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

const COMMAND: &str = "filter.other.hsbHsl";

#[test]
fn hsb_hsl_groups_preserve_the_two_choices_and_support_keyboard_edits() {
    for smart in [false, true] {
        let mut app = app();
        app.run("file.new", json!({"width":64, "height":64})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = if smart {
            let pair = json!({"inputMode":"hsl","rowOrder":"rgb"});
            super::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, pair.as_object().unwrap(), Value::Null).unwrap()
        } else {
            super::filter_dialog::open(h.state_mut(), COMMAND).unwrap()
        };
        h.run_steps(4);
        h.get_by_role_and_label(Role::Dialog, "HSB/HSL Parameters");
        for (name, selected) in [("Input mode", if smart { "HSL" } else { "RGB" }), ("Row order", if smart { "RGB" } else { "HSB" })] {
            let group = h.get_by_role_and_label(Role::RadioGroup, name);
            let options: Vec<_> = group.get_all_by_role(Role::RadioButton).map(|node| node.accesskit_node().label().unwrap()).collect();
            assert_eq!(options, ["RGB", "HSB", "HSL"]);
            assert_eq!(group.get_by_role_and_label(Role::RadioButton, selected).accesskit_node().toggled(), Some(Toggled::True));
        }
        if smart {
            let ctx = h.ctx.clone();
            h.state_mut().framework.dialogs.set_json_field(&ctx, id, "rowOrder", json!("hsl")).unwrap();
            h.run_steps(2);
            let params = super::filter_dialog::command_params(COMMAND, fields(h.state(), id));
            assert_eq!(params["inputMode"], "hsl");
            assert_eq!(params["rowOrder"], "hsl");
        } else {
            for (name, selected) in [("Input mode", "HSB"), ("Row order", "HSL")] {
                for _ in 0..15 {
                    if h.get_by_role_and_label(Role::RadioGroup, name).get_all_by_role(Role::RadioButton).any(|n| n.is_focused()) {
                        break;
                    }
                    h.key_press(Key::Tab);
                    h.run_steps(2);
                }
                h.key_press(Key::ArrowDown);
                h.run_steps(2);
                h.key_press(Key::Space);
                h.run_steps(2);
                let group = h.get_by_role_and_label(Role::RadioGroup, name);
                assert_eq!(group.get_by_role_and_label(Role::RadioButton, selected).accesskit_node().toggled(), Some(Toggled::True));
            }
            let params = super::filter_dialog::command_params(COMMAND, fields(h.state(), id));
            assert_eq!(params["inputMode"], "hsb");
            assert_eq!(params["rowOrder"], "hsl");
        }
    }
}
