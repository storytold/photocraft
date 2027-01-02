//! Tiles names the filter and gives the limits without a percent sign on either field (#32172).

use craft::ui::dialog::{HostedAlert, StandardPrompt};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::{Map, Value, json};

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

const TILES: &str = "filter.stylize.tiles";

#[test]
fn tiles_and_its_smart_filter_keep_the_corrected_value_and_wait_for_ok() {
    for smart in [false, true] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width":32,"height":24})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        let id = if smart {
            crate::filter_dialog::open_smart_edit(h.state_mut(), TILES, &Map::new(), Value::Null).unwrap()
        } else {
            crate::filter_dialog::open(h.state_mut(), TILES).unwrap()
        };
        h.run_steps(4);
        for (key, label) in [("count", "Number Of Tiles"), ("maxOffset", "Maximum Offset")] {
            for (typed, kept, commit) in [("0", 1.0, Some(Key::Tab)), ("150", 99.0, Some(Key::Enter)), ("0", 1.0, None)] {
                h.get_by_role_and_label(Role::SpinButton, label).click();
                h.run_steps(1);
                h.key_press_modifiers(Modifiers::COMMAND, Key::A);
                h.event(Event::Text(typed.into()));
                h.run_steps(1);
                if let Some(key) = commit {
                    h.key_press(key);
                } else {
                    h.get_by_role_and_label(Role::Button, "OK").click();
                }
                h.run_steps(4);
                let dialogs = &h.state().framework.dialogs;
                assert!(dialogs.get::<HostedAlert>().is_none(), "{label} {commit:?}");
                let prompt = dialogs.get::<StandardPrompt>().expect("a range prompt");
                assert_eq!(prompt.shown_title(h.state().framework.host()), "Tiles");
                h.get_by_role_and_label(Role::Label, "A value between 1 and 99 is required. Closest value inserted.");
                h.key_press(Key::Enter);
                h.run_steps(3);
                assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
                assert_eq!(fields(h.state(), id).number(key), Some(kept), "{label} {commit:?}");
            }
        }
    }
}
