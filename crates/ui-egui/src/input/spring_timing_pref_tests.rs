//! The two preferences of the spring-loaded tool keys: their values and their rows on the Tools page.

use super::*;

const ENABLED: &str = "tools.springLoadedToolShortcuts";
const TIMING: &str = "tools.springLoadedTimingMs";

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, path: &str, value: serde_json::Value) {
    h.state_mut().run("prefs.set", json!({"path": path, "value": value})).unwrap();
}

#[test]
fn timing_settings_validate_and_round_trip_through_saved_preferences() {
    use photocraft_engine::prefs::SavedPrefsExt as _;

    let mut session = photocraft_engine::session();
    let get = |s: &mut photocraft_engine::Session, path| s.execute("prefs.get", json!({"path": path})).unwrap();
    for value in [200, 2000, 1500] {
        session.execute("prefs.set", json!({"path": TIMING, "value": value})).unwrap();
        assert_eq!(get(&mut session, TIMING), value);
    }
    for invalid in [json!(199), json!(2001), json!(333.7), json!("300")] {
        assert!(session.execute("prefs.set", json!({"path": TIMING, "value": invalid})).is_err());
        assert_eq!(get(&mut session, TIMING), 1500, "rejected input leaves the previous setting");
    }
    session.execute("prefs.set", json!({"path": ENABLED, "value": false})).unwrap();
    let saved = session.prefs_to_json();
    let mut restored = photocraft_engine::session();
    restored.load_prefs_json(&saved).unwrap();
    assert_eq!(get(&mut restored, TIMING), 1500);
    assert_eq!(get(&mut restored, ENABLED), false);

    restored.load_prefs_json(r#"{"tools":{"springLoadedTimingMs":5000,"springLoadedToolShortcuts":false}}"#).unwrap();
    assert_eq!(get(&mut restored, TIMING), 2000, "a hand-edited timing loads within its valid range");
    assert_eq!(get(&mut restored, ENABLED), false);
    restored.load_prefs_json(r#"{"tools":{"overscroll":false}}"#).unwrap();
    assert_eq!(get(&mut restored, TIMING), 200);
    assert_eq!(get(&mut restored, ENABLED), true);
    assert_eq!(get(&mut restored, "tools.overscroll"), false, "loading an older file preserves adjacent settings");
}

type PrefsHarness = Harness<'static, Box<PhotocraftApp>>;

fn preferences() -> PrefsHarness {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        crate::prefs::prefs_ui::open_preferences(&mut app, "tools");
        app
    });
    h.run_steps(4);
    h
}

fn timing_field(h: &PrefsHarness) -> Option<egui_kittest::Node<'_>> {
    use egui_kittest::kittest::{NodeT, Queryable};
    h.query_all_by_role(egui::accesskit::Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|label| label.starts_with("Timing Sensitivity")))
}

fn type_timing(h: &mut PrefsHarness, text: &str, key: Key) {
    let at = timing_field(h).expect("the Timing Sensitivity number field is named in the accessibility tree").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    assert!(timing_field(h).unwrap().is_focused(), "the timing field takes input before typing {text:?}");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.to_owned()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(4);
}

#[test]
fn timing_appears_only_when_the_draft_allows_spring_loaded_shortcuts() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut h = preferences();
    assert!(timing_field(&h).is_some());
    h.get_by_role_and_label(Role::CheckBox, "Spring-loaded Tool Shortcuts").click();
    h.run_steps(4);
    assert!(timing_field(&h).is_none());
    assert!(h.state().session.prefs().tools.spring_loaded_tool_shortcuts, "an unconfirmed checkbox does not change shortcuts");

    h.get_by_role_and_label(Role::CheckBox, "Spring-loaded Tool Shortcuts").click();
    h.run_steps(4);
    timing_field(&h).expect("the row is back").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(4);
    let track = h.get_by_role_and_label(Role::Slider, "Timing Sensitivity").rect();
    let within = egui::pos2(track.left() + track.width() * 0.37, track.center().y);
    h.hover_at(within);
    h.drag_at(within);
    h.run_steps(2);
    h.drop_at(within);
    h.run_steps(2);
    let mid = timing_field(&h).unwrap().accesskit_node().numeric_value().expect("the field reports its number");
    assert!(mid > 200.0 && mid < 2000.0, "a press inside the track gives a value between the limits, got {mid}");
    assert_eq!(mid, mid.round(), "the timing is whole milliseconds");
    h.drag_at(within);
    h.run_steps(2);
    h.hover_at(track.right_center());
    h.run_steps(2);
    h.drop_at(track.right_center());
    h.run_steps(2);
    let timing = timing_field(&h).unwrap().accesskit_node().numeric_value();
    assert_eq!(timing, Some(2000.0), "the drag reaches the upper limit");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::Slider, "Timing Sensitivity").is_none());
    assert!(crate::prefs::prefs_ui::window_open(h.state()), "closing the slider leaves Preferences open");

    type_timing(&mut h, "1500", Key::Tab);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().tools.spring_loaded_timing_ms, 200, "Cancel discards the edited timing");
}

#[test]
fn timing_reports_an_invalid_number_without_rounding_a_fraction_into_the_draft() {
    use egui_kittest::kittest::{NodeT, Queryable};

    let fraction = crate::i18n::framework_i18n().format().number_ungrouped(333.7, 1);
    let mut h = preferences();
    set(&mut h, TIMING, json!(1500));
    h.run_steps(4);
    // The fraction keeps the previous value; a number out of range lands on the nearest limit.
    for (text, key, expected) in [(fraction.as_str(), Key::Tab, 1500.0), ("50", Key::Enter, 200.0), ("5000", Key::Tab, 2000.0)] {
        type_timing(&mut h, text, key);
        let alerts = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = alerts.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages.len(), 1, "{text}: one input validation alert");
        assert!(messages[0].starts_with("An integer between") && messages[0].ends_with("Closest value inserted."));
        h.get_by_role(egui::accesskit::Role::AlertDialog).get_by_label("OK").click();
        h.run_steps(4);
        assert_eq!(timing_field(&h).unwrap().accesskit_node().numeric_value(), Some(expected), "{text}");
    }
    crate::prefs::prefs_ui::apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().tools.spring_loaded_timing_ms, 2000);
}
