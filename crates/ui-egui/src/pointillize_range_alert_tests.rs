//! Pointillize and Crystallize have the same limits on Cell Size (#31657, #27715).

use craft::ui::dialog::{HostedAlert, StandardPrompt};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn pointillize_cell_size_alert() {
    check_cell_size("filter.pixelate.pointillize", "Pointillize");
}

#[test]
fn crystallize_cell_size_alert() {
    check_cell_size("filter.pixelate.crystallize", "Crystallize");
}

fn check_cell_size(command: &str, title: &str) {
    for smart in [false, true] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width":32,"height":24})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = if smart {
            crate::filter_dialog::open_smart_edit(h.state_mut(), command, &Map::new(), Value::Null).unwrap()
        } else {
            crate::filter_dialog::open(h.state_mut(), command).unwrap()
        };
        h.run_steps(4);
        for (typed, kept) in [("2", 3.0), ("301", 300.0), ("5.6", 6.0)] {
            let field = h.get_by_role_and_label(Role::SpinButton, "Cell Size");
            assert!(field.accesskit_node().value().unwrap().contains("px"));
            field.click();
            h.run_steps(1);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text(typed.into()));
            h.run_steps(1);
            h.key_press(Key::Tab);
            h.run_steps(3);
            assert_eq!(fields(h.state(), id).number("cellSize"), Some(kept));
            let dialogs = &h.state().framework.dialogs;
            assert!(dialogs.get::<HostedAlert>().is_none());
            if typed == "5.6" {
                assert!(dialogs.get::<StandardPrompt>().is_none());
            } else {
                let prompt = dialogs.get::<StandardPrompt>().expect("a range prompt");
                assert_eq!(prompt.shown_title(h.state().framework.host()), title);
                h.get_by_role_and_label(Role::Label, "A value between 3 and 300 is required. Closest value inserted.");
                h.key_press(Key::Enter);
                h.run_steps(3);
            }
        }
    }
}
