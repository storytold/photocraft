//! Preferences affect real key events and canvas interactions, with input time driven by the harness.

use super::*;

const ENABLED: &str = "tools.springLoadedToolShortcuts";
const TIMING: &str = "tools.springLoadedTimingMs";

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, path: &str, value: serde_json::Value) {
    h.state_mut().run("prefs.set", json!({"path": path, "value": value})).unwrap();
}

fn hold_eraser(h: &mut Harness<'static, Box<PhotocraftApp>>, duration: f64) {
    down(h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "the tool switches on key-down");
    wait(h, duration);
    up(h, Key::E);
}

#[test]
fn default_timing_distinguishes_a_short_tap_from_a_quarter_second_hold() {
    let mut h = harness(Tool::Brush);
    hold_eraser(&mut h, 0.10);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "a short tap stays on the new tool");
    h.state_mut().ui.tool = Tool::Brush;
    hold_eraser(&mut h, 0.215);
    assert_eq!(h.state().ui.tool, Tool::Brush, "a quarter-second hold restores the old tool at the default timing");
}

#[test]
fn a_custom_timing_delays_spring_back_but_canvas_use_still_restores() {
    let mut h = harness(Tool::Brush);
    set(&mut h, TIMING, json!(1500));
    hold_eraser(&mut h, 1.0);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    h.state_mut().ui.tool = Tool::Brush;
    hold_eraser(&mut h, 2.0);
    assert_eq!(h.state().ui.tool, Tool::Brush);

    down(&mut h, Key::E);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush, "using the canvas makes even a short hold temporary");
}

#[test]
fn switching_off_spring_loaded_shortcuts_keeps_the_new_tool() {
    let mut h = harness(Tool::Brush);
    set(&mut h, ENABLED, json!(false));
    down(&mut h, Key::E);
    click(&mut h, 200.0, 150.0, Modifiers::NONE);
    wait(&mut h, 0.4);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser, "there is no spring-back even after canvas use");
    assert!(h.state().ui.spring.is_none());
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

#[test]
fn the_hold_threshold_includes_a_release_at_the_deadline() {
    let mut h = harness(Tool::Brush);
    set(&mut h, TIMING, json!(500));
    h.input_mut().time = Some(3.0);
    down(&mut h, Key::E);
    let pressed_at = h.state().ui.spring.as_ref().expect("the tool key is held").since;
    h.input_mut().time = Some(pressed_at + 0.5);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Brush, "a release precisely at the threshold restores the previous tool");
}

#[test]
fn disabling_spring_loading_during_a_hold_cancels_the_pending_restore() {
    let mut h = harness(Tool::Brush);
    down(&mut h, Key::E);
    assert!(h.state().ui.spring.is_some());
    set(&mut h, ENABLED, json!(false));
    wait(&mut h, 0.4);
    up(&mut h, Key::E);
    assert_eq!(h.state().ui.tool, Tool::Eraser);
    assert!(h.state().ui.spring.is_none());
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
    use egui_kittest::kittest::Queryable;

    let mut h = preferences();
    assert!(timing_field(&h).is_some());
    h.get_by_role_and_label(Role::CheckBox, "Spring-loaded Tool Shortcuts").click();
    h.run_steps(4);
    assert!(timing_field(&h).is_none());
    assert!(h.state().session.prefs().tools.spring_loaded_tool_shortcuts, "an unconfirmed checkbox does not change shortcuts");

    h.get_by_role_and_label(Role::CheckBox, "Spring-loaded Tool Shortcuts").click();
    h.run_steps(4);
    assert!(timing_field(&h).is_some());
    type_timing(&mut h, "1500", Key::Tab);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().tools.spring_loaded_timing_ms, 200, "Cancel discards the edited timing");
}

#[test]
fn timing_reports_an_invalid_number_without_rounding_a_fraction_into_the_draft() {
    use egui_kittest::kittest::Queryable;

    let fraction = crate::i18n::framework_i18n().format().number_ungrouped(333.7, 1);
    for (text, key, expected) in [("50", Key::Enter, 200), ("5000", Key::Tab, 2000), (fraction.as_str(), Key::Tab, 1500)] {
        let mut h = preferences();
        set(&mut h, TIMING, json!(1500));
        h.run_steps(4);
        type_timing(&mut h, text, key);
        let alerts = h.state().framework.dialogs.open_dialogs();
        let messages: Vec<_> = alerts.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
        assert_eq!(messages.len(), 1, "{text}: one input validation alert");
        assert!(messages[0].starts_with("An integer between") && messages[0].ends_with("Closest value inserted."));
        h.get_by_role(egui::accesskit::Role::AlertDialog).get_by_label("OK").click();
        h.run_steps(4);
        crate::prefs::prefs_ui::apply_window(h.state_mut()).unwrap();
        assert_eq!(h.state().session.prefs().tools.spring_loaded_timing_ms, expected, "{text}");
    }
}

#[test]
fn the_popup_slider_is_keyboard_reachable_and_uses_whole_milliseconds() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut h = preferences();
    let label = "Timing Sensitivity";
    let field = timing_field(&h).expect("the Timing Sensitivity field");
    field.click();
    h.run_steps(2);
    assert!(timing_field(&h).unwrap().is_focused());

    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(4);
    let track = h.get_by_role_and_label(Role::Slider, label).rect();
    let quarter = egui::pos2(track.left() + track.width() * 0.25, track.center().y);
    let middle = track.center();
    h.hover_at(quarter);
    h.drag_at(quarter);
    h.run_steps(2);
    h.hover_at(middle);
    h.run_steps(2);
    h.drop_at(middle);
    h.run_steps(2);
    let timing = timing_field(&h).unwrap().accesskit_node().numeric_value().unwrap();
    assert!(timing > 200.0 && timing < 2000.0 && timing.fract() == 0.0, "the slider changes the draft by whole milliseconds: {timing}");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::Slider, label).is_none());
    assert!(crate::prefs::prefs_ui::window_open(h.state()), "closing the slider leaves Preferences open");
}
