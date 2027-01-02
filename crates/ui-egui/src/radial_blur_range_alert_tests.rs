//! Amount has plain bounds. The two Center coordinates still use percentages (#30137).

use craft::ui::dialog::{HostedAlert, StandardPrompt};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::filter_dialog::{open, open_smart_edit, rows::RADIAL_BLUR};
use crate::new_doc_remember_tests::{AppHarness, app, harness};
use crate::new_layer_ui::testing::fields;

fn type_number(h: &mut AppHarness, name: &str, typed: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(typed.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
}

#[test]
fn radial_blur_only_reports_plain_limits_for_amount() {
    for (smart, typed, limit) in [(false, "0", 1.0), (true, "500", 100.0)] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width":32,"height":24})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = if smart { open_smart_edit(h.state_mut(), RADIAL_BLUR, &Map::new(), Value::Null).unwrap() } else { open(h.state_mut(), RADIAL_BLUR).unwrap() };
        h.run_steps(4);
        let amount = h.get_by_role_and_label(Role::SpinButton, "Amount");
        assert!(!amount.accesskit_node().value().unwrap().contains('%'));
        type_number(&mut h, "Amount", typed);
        assert_eq!(fields(h.state(), id).number("amount"), Some(limit));
        let host = h.state().framework.host();
        let dialogs = &h.state().framework.dialogs;
        let alert = dialogs.get::<StandardPrompt>().expect("a single range prompt");
        assert!(dialogs.get::<HostedAlert>().is_none());
        assert_eq!(alert.shown_title(host), "Radial Blur");
        assert_eq!(alert.shown_message(host), "A value between 1 and 100 is required. Closest value inserted.");
        h.get_by_role_and_label(Role::Label, &alert.shown_message(host));
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
        assert_eq!(fields(h.state(), id).number("amount"), Some(limit));

        type_number(&mut h, "Center X", "150");
        h.get_by_role_and_label(Role::AlertDialog, "PhotoCraft");
        assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
    }
}
