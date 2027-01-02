//! Custom's Scale and Offset alerts show ungrouped integers in either number region (#27901).

use craft::ui::runtime::frame::{FrameInput, set_input};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn custom_filter_alert_names_the_edited_range_even_at_both_limits() {
    let command = "filter.other.custom";
    for (region, smart) in [("de-DE", false), ("en-US", true)] {
        let mut app = app();
        app.framework.use_number_region(region);
        set_input(app.ctx(), FrameInput::new(Default::default()).host(std::sync::Arc::clone(app.framework.host())));
        app.run("file.new", json!({"width":16,"height":16})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = if smart {
            super::filter_dialog::open_smart_edit(h.state_mut(), command, &Map::new(), Value::Null).unwrap()
        } else {
            super::filter_dialog::open(h.state_mut(), command).unwrap()
        };
        h.run_steps(4);
        for (name, typed, low, kept) in [
            ("Scale", "0", 1, 1),
            ("Offset", "-123456", -9999, -9999),
            ("Scale", "123456", 1, 9999),
            ("Offset", "123456", -9999, 9999),
            ("Scale", "123456", 1, 9999),
        ] {
            h.get_by_role_and_label(Role::SpinButton, name).click();
            h.run_steps(1);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text(typed.into()));
            h.run_steps(1);
            h.key_press(Key::Tab);
            h.run_steps(3);
            let alert = h.get_by_role(Role::AlertDialog);
            let message = format!("An integer between {low} and 9999 is required. Closest value inserted.");
            assert_eq!(alert.accesskit_node().description().as_deref(), Some(message.as_str()), "{region} {name} {typed}");
            assert_eq!(alert.accesskit_node().label().as_deref(), Some("Custom"));
            assert_eq!(fields(h.state(), id).number(&name.to_lowercase()), Some(f64::from(kept)));
            h.key_press(Key::Enter);
            h.run_steps(3);
        }
    }
}
