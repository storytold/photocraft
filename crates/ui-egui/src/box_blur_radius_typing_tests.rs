//! Box Blur accepts only whole pixels when typing the radius (#27231).

use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn box_blur_radius_keeps_the_selection_and_joins_digits_across_separators() {
    for region in ["en-US", "de-DE"] {
        for separator in [".", ","] {
            let mut app = app();
            app.framework.use_number_region(region);
            let input = craft::ui::runtime::frame::FrameInput::new(Default::default()).host(std::sync::Arc::clone(app.framework.host()));
            craft::ui::runtime::frame::set_input(app.ctx(), input);
            app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
            let mut h = harness(app);
            crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
            let id = crate::filter_dialog::open(h.state_mut(), "filter.blur.boxBlur").unwrap();
            h.run_steps(4);
            let radius = h.get_by_role_and_label(Role::SpinButton, "Radius");
            let previous = radius.accesskit_node().value();
            radius.click();
            h.run_steps(1);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text(separator.into()));
            h.run_steps(1);
            assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().value(), previous);
            for key in ["3", separator, "6"] {
                h.event(Event::Text(key.into()));
                h.run_steps(1);
            }
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert_eq!(fields(h.state(), id).number("radius"), Some(36.0), "{region} {separator}");
        }
    }
}
