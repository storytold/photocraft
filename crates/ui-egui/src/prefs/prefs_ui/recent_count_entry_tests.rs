//! #25911: Preferences › File Handling › Recent File List Contains. Typing takes digits and a minus only. A number
//! past 0 … 100 keeps the closest end, an emptied field gets its previous value back, and each says so in one alert.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::super::{apply_window, open_preferences, window_open};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CLOSEST: &str = "An integer between 0 and 100 is required. Closest value inserted.";
const PREVIOUS: &str = "Invalid numeric entry. An integer between 0 and 100 is required. Previous value inserted.";

/// An app with Preferences open on File Handling.
fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1400.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        open_preferences(&mut app, "fileHandling");
        app
    });
    h.run_steps(4);
    assert!(window_open(h.state()), "Preferences did not open");
    h
}

fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::SpinButton, "Recent File List Contains").accesskit_node().value().unwrap_or_default()
}

/// Selects the field's number and types `text` over it, a key at a time.
fn type_over(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Recent File List Contains").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    for key in text.chars() {
        h.event(egui::Event::Text(key.to_string()));
        h.run_steps(1);
    }
}

fn leave_with(h: &mut H, key: egui::Key) {
    h.key_press(key);
    h.run_steps(4);
}

/// Empties the field.
fn clear(h: &mut H) {
    type_over(h, "");
    h.key_press(egui::Key::Backspace);
    h.run_steps(1);
    assert_eq!(shown(h), "", "the field is empty");
}

/// The value in the window's draft: what Apply or OK would write.
fn drafted(h: &H) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let values = open.iter().find_map(|d| d.fields.as_ref()?.get("values")).expect("the Preferences draft");
    values["fileHandling"]["recentFileCount"].clone()
}

/// The messages of the alerts on screen.
fn alerts(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::AlertDialog).map(|alert| alert.accesskit_node().description().unwrap_or_default()).collect()
}

fn ok_on_the_alert(h: &mut H) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
    assert!(alerts(h).is_empty(), "OK closes the alert, and it does not come back");
    assert!(window_open(h.state()), "Preferences stays open under the alert");
}

#[test]
fn typing_takes_digits_and_a_leading_minus_only() {
    let mut h = window();
    for (typed, text) in [("1a.0", "10"), ("7.5", "75"), ("7,5", "75"), ("-5", "-5")] {
        type_over(&mut h, typed);
        assert_eq!(shown(&h), text, "{typed}");
    }
    let before = drafted(&h);
    type_over(&mut h, "x");
    assert_eq!(shown(&h), "-5", "a refused letter does not replace the selected number");
    assert_eq!(drafted(&h), before);
}

#[test]
fn a_number_past_the_range_keeps_the_closest_end_with_the_alert() {
    for key in [egui::Key::Tab, egui::Key::Enter] {
        for (typed, end) in [("101", 100), ("-5", 0)] {
            let mut h = window();
            type_over(&mut h, typed);
            leave_with(&mut h, key);
            assert_eq!(alerts(&h), [CLOSEST], "{typed} {key:?}");
            assert_eq!(drafted(&h), end, "{typed} {key:?}");
            ok_on_the_alert(&mut h);
            assert_eq!(shown(&h), end.to_string(), "{typed} {key:?}");
        }
    }
}

#[test]
fn an_emptied_field_gets_its_previous_value_back_with_the_alert() {
    for key in [egui::Key::Tab, egui::Key::Enter] {
        let mut h = window();
        type_over(&mut h, "55");
        leave_with(&mut h, egui::Key::Tab);
        assert_eq!(drafted(&h), 55);
        clear(&mut h);
        leave_with(&mut h, key);
        assert_eq!(alerts(&h), [PREVIOUS], "{key:?}");
        ok_on_the_alert(&mut h);
        assert_eq!((drafted(&h), shown(&h)), (json!(55), "55".to_owned()), "{key:?}");
    }
}

#[test]
fn a_minus_alone_is_no_number_and_gets_the_previous_value_back() {
    for key in [egui::Key::Tab, egui::Key::Enter] {
        let mut h = window();
        let before = drafted(&h);
        type_over(&mut h, "-");
        leave_with(&mut h, key);
        assert_eq!(alerts(&h), [PREVIOUS], "{key:?}");
        ok_on_the_alert(&mut h);
        assert_eq!(drafted(&h), before, "{key:?}");
    }
}

#[test]
fn numbers_in_the_range_are_stored_without_an_alert() {
    for typed in [0_u32, 55] {
        let mut h = window();
        type_over(&mut h, &typed.to_string());
        leave_with(&mut h, egui::Key::Tab);
        assert!(alerts(&h).is_empty(), "{typed}: {:?}", alerts(&h));
        apply_window(h.state_mut()).unwrap();
        assert_eq!(h.state().session.prefs().file_handling.recent_file_count, typed);
    }
}

#[test]
fn enter_on_a_number_in_the_range_goes_on_to_ok() {
    for typed in [0_u32, 55] {
        let mut h = window();
        type_over(&mut h, &typed.to_string());
        leave_with(&mut h, egui::Key::Enter);
        assert!(alerts(&h).is_empty(), "{typed}: {:?}", alerts(&h));
        assert!(!window_open(h.state()), "{typed}: Enter closes Preferences through OK");
        assert_eq!(h.state().session.prefs().file_handling.recent_file_count, typed);
    }
}
