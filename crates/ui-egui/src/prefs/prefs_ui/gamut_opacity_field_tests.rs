use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Format, I18n};
use craft::ui::runtime::env::{Env, RootEnv};
use craft::ui::runtime::frame::{FrameInput, set_input};
use craft::ui::runtime::words::CommonWords;
use craft::ui::sections::SectionWords;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::super::{apply_window, open_preferences, window_open};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const KEY: &str = "transparencyAndGamut.gamutWarningOpacity";
const EXPECTED_ALERT: &str = "An integer between 1 and 100 is required. Closest value inserted.";

fn window() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_format(Format::from_tag("en"));
    let host = Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "test" }).i18n(Arc::new(i18n)).build();
    set_input(&ctx, FrameInput::new(RootEnv::default()).host(Arc::new(host)));
    open_preferences(&mut app, "transparencyAndGamut");
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(4);
    assert!(window_open(h.state()));
    h
}

fn opacity_field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':').eq_ignore_ascii_case("Gamut warning opacity")))
        .expect("the Gamut warning opacity field")
}

fn slider_button(h: &H) -> egui_kittest::Node<'_> {
    let mut buttons = h.query_all_by_role(Role::Button).filter(|node| node.accesskit_node().label().is_some_and(|name| name == "Slider"));
    let button = buttons.next().expect("the Gamut warning opacity popup slider button");
    assert!(buttons.next().is_none(), "only one popup slider button on Transparency & Gamut");
    button
}

fn popup_slider(h: &H) -> Option<egui_kittest::Node<'_>> {
    h.query_all_by_role(Role::Slider)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':').eq_ignore_ascii_case("Gamut warning opacity")))
}

fn type_and_tab(h: &mut H, text: &str) {
    opacity_field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.into()));
    }
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn drafted(h: &H) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let values = open.iter().find_map(|dialog| dialog.fields.as_ref()?.get("values")).expect("the Preferences draft");
    values["transparencyAndGamut"]["gamutWarningOpacity"].clone()
}

fn dismiss_alert(h: &mut H) {
    let alert = h.get_by_role(Role::AlertDialog);
    assert_eq!(alert.accesskit_node().label().as_deref(), Some("Preferences"));
    assert_eq!(alert.accesskit_node().description().as_deref(), Some(EXPECTED_ALERT));
    let chrome = Env::of_root(h.state().ctx());
    let ok = chrome.view().resolve(&chrome.words::<CommonWords>().ok);
    let close = chrome.view().resolve(&chrome.words::<SectionWords>().close);
    let buttons: Vec<_> = alert.query_all_by_role(Role::Button).map(|button| button.accesskit_node().label()).collect();
    assert_eq!(buttons.iter().filter(|label| label.as_deref() == Some(ok.as_str())).count(), 1, "{buttons:?}");
    assert!(
        buttons.len() <= 2 && buttons.iter().all(|label| matches!(label.as_deref(), Some(name) if name == ok.as_str() || name == close.as_str())),
        "the only optional control is the standard title-row Close button: {buttons:?}",
    );
    alert.get_by_label(ok.as_str()).click();
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 0);
    assert!(window_open(h.state()));
}

fn drag_slider_to(h: &mut H, fraction: f32) {
    let track = popup_slider(h).expect("the popup slider is open").rect();
    let start = track.center();
    let target = egui::pos2(track.left() + track.width() * fraction, track.center().y);
    h.hover_at(start);
    h.drag_at(start);
    h.run_steps(2);
    h.hover_at(target);
    h.run_steps(2);
    h.drop_at(target);
    h.run_steps(2);
}

#[test]
fn gamut_opacity_popup_slider_changes_field_and_stored_value() {
    let mut h = window();
    assert_eq!(drafted(&h), 100);
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("100"));

    slider_button(&h).click();
    h.run_steps(4);
    assert!(popup_slider(&h).is_some(), "clicking the Slider button opens the popup slider");

    drag_slider_to(&mut h, 0.0);
    assert_eq!(drafted(&h), 1);
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("1"));

    drag_slider_to(&mut h, 1.0);
    assert_eq!(drafted(&h), 100);
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("100"));

    drag_slider_to(&mut h, 0.4);
    let mid = drafted(&h).as_u64().expect("integer draft value");
    assert!(mid > 1 && mid < 100, "slider drag lands inside 1..=100, got {mid}");
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some(mid.to_string().as_str()));

    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(popup_slider(&h).is_none(), "Escape closes the popup slider");
    assert!(window_open(h.state()), "closing the popup slider leaves Preferences open");

    apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().transparency_and_gamut.gamut_warning_opacity, mid as u32);
    assert_eq!(h.state().session.prefs().to_json()["transparencyAndGamut"]["gamutWarningOpacity"], mid);
}

#[test]
fn gamut_opacity_out_of_range_values_show_preferences_alert_and_clamp() {
    let mut h = window();
    for (text, expected) in [("150", 100), ("0", 1), ("556", 100), ("-5", 1)] {
        type_and_tab(&mut h, text);
        dismiss_alert(&mut h);
        assert_eq!(drafted(&h), expected, "{text}");
        assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some(expected.to_string().as_str()), "{text}");
    }

    type_and_tab(&mut h, "50");
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 0);
    assert_eq!(drafted(&h), 50);

    type_and_tab(&mut h, "-5");
    dismiss_alert(&mut h);
    assert_eq!(drafted(&h), 1);

    apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().transparency_and_gamut.gamut_warning_opacity, 1);
}

#[test]
fn gamut_opacity_keeps_only_digits_and_restores_non_digit_input_without_alert() {
    let mut h = window();
    type_and_tab(&mut h, "5.5");
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 0);
    assert_eq!(drafted(&h), 55);
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("55"));

    for non_digit in ["abc", "-", ""] {
        type_and_tab(&mut h, non_digit);
        assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 0, "{non_digit:?}");
        assert_eq!(drafted(&h), 55, "{non_digit:?}");
        assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("55"), "{non_digit:?}");
    }

    type_and_tab(&mut h, "42%");
    assert_eq!(h.query_all_by_role(Role::AlertDialog).count(), 0);
    assert_eq!(drafted(&h), 42);
    assert_eq!(opacity_field(&h).accesskit_node().value().as_deref(), Some("42"));

    apply_window(h.state_mut()).unwrap();
    assert_eq!(h.state().session.prefs().transparency_and_gamut.gamut_warning_opacity, 42);
    assert_eq!(h.state_mut().run("prefs.get", json!({"path": KEY})).unwrap(), 42);
    assert!(h.state_mut().run("prefs.set", json!({"path": KEY, "value": 0})).is_err());
    assert!(h.state_mut().run("prefs.set", json!({"path": KEY, "value": 101})).is_err());
    h.state_mut().run("prefs.set", json!({"path": KEY, "value": 75})).unwrap();
    assert_eq!(h.state().session.prefs().transparency_and_gamut.gamut_warning_opacity, 75);
}
