//! #25960: Preferences › Performance. A whole number typed past the range of History States (1 … 1000), Cache Levels
//! (1 … 8) or the memory field (96 MB … the reachable memory) keeps the closest end and says so once, in the reference
//! application's "Preferences" alert with the error icon and OK. A value in range raises none.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::Value;

use super::super::{apply_window, open_preferences, window_open};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with Preferences open on Performance.
fn window() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 1000.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.use_en_us_number_region();
        open_preferences(&mut app, "performance");
        app
    });
    h.run_steps(4);
    assert!(window_open(h.state()), "Preferences did not open");
    h
}

/// The number field labelled `label`.
fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    let found = h.query_all_by_role(Role::SpinButton).find(named);
    found
        .unwrap_or_else(|| panic!("no {label} field among {:?}", h.query_all_by_role(Role::SpinButton).map(|n| n.accesskit_node().label()).collect::<Vec<_>>()))
}

/// Types `text` over the field's number and leaves the field with Tab.
fn type_into(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The Performance value `key` in the window's draft: what Apply or OK would write.
fn drafted(h: &H, key: &str) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let values = open.iter().find_map(|d| d.fields.as_ref()?.get("values").cloned()).expect("the Preferences window is open");
    values["performance"][key].clone()
}

/// The messages of the alerts on screen, each checked to be the "Preferences" alert.
fn alerts(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::AlertDialog)
        .map(|alert| {
            assert_eq!(alert.accesskit_node().label().as_deref(), Some("Preferences"), "the alert's title");
            alert.accesskit_node().description().unwrap_or_default()
        })
        .collect()
}

/// Clicks OK on the alert, not on the Preferences window under it.
fn ok_on_the_alert(h: &mut H) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
}

#[test]
fn counts_typed_past_their_range_keep_the_closest_end_and_alert_once() {
    let cases = [
        ("History States", "historyStates", "0", 1, "An integer between 1 and 1000 is required. Closest value inserted."),
        ("History States", "historyStates", "5000", 1000, "An integer between 1 and 1000 is required. Closest value inserted."),
        ("Cache Levels", "cacheLevels", "0", 1, "An integer between 1 and 8 is required. Closest value inserted."),
        ("Cache Levels", "cacheLevels", "9", 8, "An integer between 1 and 8 is required. Closest value inserted."),
    ];
    for (label, key, typed, end, message) in cases {
        let mut h = window();
        type_into(&mut h, label, typed);
        assert_eq!(alerts(&h), [message], "{label} {typed}: the alert says what was done");
        assert_eq!(drafted(&h, key), end, "{label} {typed}: the closest end is kept");
        h.run_steps(4);
        assert_eq!(alerts(&h).len(), 1, "{label} {typed}: one alert, not one per frame");
        ok_on_the_alert(&mut h);
        assert!(alerts(&h).is_empty(), "{label} {typed}: OK closes the alert");
        assert!(window_open(h.state()), "{label} {typed}: Preferences stays open under the alert");
        type_into(&mut h, label, "5");
        assert!(alerts(&h).is_empty(), "{label} 5: a value in range raises no alert");
        assert_eq!(drafted(&h, key), 5);
        apply_window(h.state_mut()).unwrap();
        let p = h.state().session.prefs().performance.clone();
        assert_eq!(if key == "historyStates" { p.history_states } else { p.cache_levels }, 5, "{label}: Apply writes the field's value");
    }
}

#[test]
fn the_memory_field_alerts_past_its_range() {
    let Some(ram) = photocraft_engine::memory::reachable_memory().map(|ram| ram >> 20).filter(|ram| *ram > 96) else { return };
    let label = "Let PhotoCraft Use";
    let shown = |h: &H| field(h, label).accesskit_node().numeric_value();
    for (typed, end) in [("10", 96), ("999999999", ram)] {
        let mut h = window();
        type_into(&mut h, label, typed);
        assert_eq!(alerts(&h), [format!("An integer between 96 and {ram} is required. Closest value inserted.")], "{typed}");
        assert_eq!(shown(&h), Some(end as f64), "{typed}: the closest end is kept");
        ok_on_the_alert(&mut h);
        assert!(alerts(&h).is_empty());
    }
    let mut h = window();
    type_into(&mut h, label, "1000");
    assert!(alerts(&h).is_empty(), "1000 is in range: {:?}", alerts(&h));
    assert_eq!(shown(&h), Some(1000.0));
}

#[test]
fn letters_keep_the_previous_value_without_an_alert() {
    let mut h = window();
    let before = drafted(&h, "historyStates");
    type_into(&mut h, "History States", "abc");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(drafted(&h, "historyStates"), before);
}

/// A fraction in the range is rounded as before, without an alert: the reference application wasn't measured there.
#[test]
fn a_fraction_in_the_range_raises_no_alert() {
    let mut h = window();
    type_into(&mut h, "Cache Levels", "2.5");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    let kept = drafted(&h, "cacheLevels").as_u64().unwrap();
    assert!((2..=3).contains(&kept), "{kept}");
}
