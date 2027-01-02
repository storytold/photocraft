//! #25778: Match Color's Luminance, Color Intensity and Fade take whole numbers, read typed text without its decimal
//! mark, and a typed value past the range becomes the closest end and shows the alert titled "Match Color".

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CMD: &str = "image.adjustments.matchColor";

type H = Harness<'static, Box<PhotocraftApp>>;

fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = crate::filter_dialog::open(&mut app, CMD).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn val(h: &H, id: DialogId, key: &str) -> f64 {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    let value: Value = serde_json::to_value(&fields).unwrap().get(key).cloned().unwrap_or(Value::Null);
    value.as_f64().unwrap_or_else(|| panic!("{key} is a number, not {value}"))
}

/// The open alerts as `(title, message)`: the message from the dialog host, the title as the alert window is announced.
fn alerts(h: &H) -> Vec<(String, String)> {
    let messages: Vec<String> =
        h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect();
    let titles: Vec<String> = h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect();
    messages.into_iter().enumerate().map(|(i, m)| (titles.get(i).cloned().unwrap_or_default(), m)).collect()
}

fn dismiss_alerts(h: &mut H) {
    for _ in 0..4 {
        if alerts(h).is_empty() {
            break;
        }
        h.key_press(Key::Enter);
        h.run_steps(4);
    }
    assert!(alerts(h).is_empty(), "Enter dismisses the alerts: {:?}", alerts(h));
}

fn spin_labels(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::SpinButton).filter_map(|n| n.accesskit_node().label()).collect()
}

fn focus(h: &mut H, name: &str) {
    let labels = spin_labels(h);
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field among {labels:?}"))
        .click();
    h.run_steps(2);
}

fn focused_label(h: &H) -> Option<String> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Types `input` over the field named `label` and leaves it with Tab.
fn type_field(h: &mut H, label: &str, input: &str) {
    focus(h, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

const WIDE: &str = "An integer between 1 and 200 is required. Closest value inserted.";
const FADE: &str = "An integer between 0 and 100 is required. Closest value inserted.";

#[test]
fn out_of_range_values_insert_the_closest_end_and_show_the_alert() {
    let (mut h, id) = open();
    for (label, key, typed, limit, message) in
        [("Luminance", "luminance", "999", 200.0, WIDE), ("Color Intensity", "intensity", "0", 1.0, WIDE), ("Fade", "fade", "150", 100.0, FADE)]
    {
        type_field(&mut h, label, typed);
        assert_eq!(alerts(&h), vec![("Match Color".to_owned(), message.to_owned())], "{label} {typed}");
        assert_eq!(val(&h, id, key), limit, "{label} {typed}");
        dismiss_alerts(&mut h);
        assert_eq!(focused_label(&h).as_deref().map(|l| l.trim_end_matches(':')), Some(label), "focus returns to {label}");
    }
}

#[test]
fn the_decimal_mark_is_dropped_and_letters_are_ignored() {
    let (mut h, id) = open();
    type_field(&mut h, "Luminance", "12.7");
    assert_eq!(val(&h, id, "luminance"), 127.0);
    type_field(&mut h, "Fade", "4a2");
    assert_eq!(val(&h, id, "fade"), 42.0);
    assert!(alerts(&h).is_empty(), "in-range values show no alert: {:?}", alerts(&h));
}

#[test]
fn arrow_keys_step_by_one_and_by_ten_with_shift_without_an_alert() {
    let (mut h, id) = open();
    focus(&mut h, "Luminance");
    let start = val(&h, id, "luminance");
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(val(&h, id, "luminance"), start + 1.0);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(val(&h, id, "luminance"), start);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(val(&h, id, "luminance"), start + 10.0);
    // Past the top the arrows stop at the end and never alert.
    for _ in 0..12 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
        h.run_steps(1);
    }
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(val(&h, id, "luminance"), 200.0);
    assert!(alerts(&h).is_empty(), "arrows never alert: {:?}", alerts(&h));
}

fn two_document_harness() -> H {
    let doc = |name: &str| Document::with_background(name, Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc("source"), None);
    session.add_document(doc("target"), None);
    let app = PhotocraftApp::new(session, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn amounts_of(h: &H, id: DialogId) -> [f64; 3] {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    let f = dialog.fields();
    ["luminance", "intensity", "fade"].map(|key| f.number(key).unwrap_or_else(|| panic!("{key} is a number")))
}

fn set_field(h: &mut H, id: DialogId, key: &str, value: serde_json::Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

/// autocraft-bot: the three rows are custom ones, which the framework does not remember, so the dialog keeps them
/// itself: a confirmed Match Color reopens with its amounts.
#[test]
fn the_amounts_of_the_last_confirmed_match_color_come_back() {
    let mut h = two_document_harness();
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(amounts_of(&h, id), [100.0, 100.0, 0.0], "the first opening starts at the defaults");
    set_field(&mut h, id, "source", json!("0"));
    for (key, value) in [("luminance", 150), ("intensity", 80), ("fade", 25)] {
        set_field(&mut h, id, key, json!(value));
    }
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(8);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closed the dialog");
    let again = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    assert_eq!(amounts_of(&h, again), [150.0, 80.0, 25.0], "Match Color reopens with the confirmed amounts");
}

/// A value set from outside the row (`ui.dialog.set`) is held to the row's range as the schema's range row held it: one
/// past the range, or no number, is refused and the amount stays; a fraction in range is kept as the whole number.
#[test]
fn a_set_value_past_the_range_is_refused_and_a_fraction_is_kept_whole() {
    let mut h = two_document_harness();
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for (key, value) in
        [("luminance", json!(999)), ("luminance", json!(0)), ("intensity", json!(0.5)), ("fade", json!(101)), ("fade", json!(-1)), ("fade", json!("12"))]
    {
        let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value.clone());
        assert!(set.is_err(), "{key} {value} is refused");
    }
    assert_eq!(amounts_of(&h, id), [100.0, 100.0, 0.0], "a refused value leaves the amounts");
    for (key, value) in [("luminance", json!(200)), ("intensity", json!(1)), ("fade", json!(100))] {
        set_field(&mut h, id, key, value);
    }
    assert_eq!(amounts_of(&h, id), [200.0, 1.0, 100.0], "the ends are accepted");
    set_field(&mut h, id, "luminance", json!(150.4));
    assert_eq!(amounts_of(&h, id)[0], 150.0, "a fraction in range is stored whole, before any pass shows it");
}
