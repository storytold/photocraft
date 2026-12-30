//! #26055: Replace Color's Hue, Saturation and Lightness show a positive value with its plus sign ("+12"), and
//! Fuzziness, Hue, Saturation and Lightness take whole numbers: a value typed past the range inserts the closest limit
//! and a typed fraction rounds half up, each with the field's integer alert, as in the reference application.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::REPLACE_COLOR;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = super::open(&mut app, REPLACE_COLOR).unwrap();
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
    serde_json::to_value(&fields).unwrap().get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("{key} is a number"))
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(4);
}

fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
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

/// The number field named `name`.
fn spin<'a>(h: &'a H, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
}

/// The text the field named `name` shows.
fn shown(h: &H, name: &str) -> String {
    spin(h, name).accesskit_node().value().unwrap_or_default().trim().to_owned()
}

/// Types `input` over the field named `label` and leaves it with Tab.
fn type_field(h: &mut H, label: &str, input: &str) {
    spin(h, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn integer_alert(low: i32, high: i32) -> String {
    format!("An integer between {low} and {high} is required. Closest value inserted.")
}

#[test]
fn positive_shifts_show_a_plus_sign_and_zero_and_negative_ones_do_not() {
    let (mut h, id) = open();
    for (label, key) in [("Hue", "hue"), ("Saturation", "saturation"), ("Lightness", "lightness")] {
        set(&mut h, id, key, json!(12));
        assert_eq!(shown(&h, label), "+12", "{label} 12");
        set(&mut h, id, key, json!(0));
        assert_eq!(shown(&h, label), "0", "{label} 0");
        set(&mut h, id, key, json!(-5));
        let negative = shown(&h, label);
        assert!(!negative.starts_with('+') && negative.ends_with('5') && negative.len() > 1, "{label} -5 shows {negative:?}");
    }
    set(&mut h, id, "hue", json!(180));
    assert_eq!(shown(&h, "Hue"), "+180");
    // Fuzziness is not a shift: no sign.
    set(&mut h, id, "fuzziness", json!(12));
    assert_eq!(shown(&h, "Fuzziness"), "12");
}

#[test]
fn a_value_past_the_range_alerts_and_inserts_the_closest_limit() {
    let (mut h, id) = open();
    let cases = [
        ("Fuzziness", "fuzziness", "999", 200.0, integer_alert(0, 200)),
        ("Fuzziness", "fuzziness", "-3", 0.0, integer_alert(0, 200)),
        ("Hue", "hue", "500", 180.0, integer_alert(-180, 180)),
        ("Hue", "hue", "-500", -180.0, integer_alert(-180, 180)),
        ("Saturation", "saturation", "150", 100.0, integer_alert(-100, 100)),
        ("Lightness", "lightness", "-150", -100.0, integer_alert(-100, 100)),
    ];
    for (label, key, typed, limit, alert) in cases {
        type_field(&mut h, label, typed);
        assert_eq!(alerts(&h), vec![alert], "{label} {typed}");
        assert_eq!(val(&h, id, key), limit, "{label} {typed}");
        dismiss_alerts(&mut h);
    }
}

#[test]
fn a_typed_fraction_alerts_and_rounds_half_up() {
    let (mut h, id) = open();
    let cases = [
        ("Hue", "hue", "-12.5", -12.0, integer_alert(-180, 180)),
        ("Hue", "hue", "12.5", 13.0, integer_alert(-180, 180)),
        ("Fuzziness", "fuzziness", "40.5", 41.0, integer_alert(0, 200)),
    ];
    for (label, key, typed, rounded, alert) in cases {
        type_field(&mut h, label, typed);
        assert_eq!(alerts(&h), vec![alert], "{label} {typed}");
        assert_eq!(val(&h, id, key), rounded, "{label} {typed}");
        dismiss_alerts(&mut h);
    }
    assert_eq!(shown(&h, "Hue"), "+13", "the rounded Hue keeps its plus sign");
    // A whole number inside the range is taken as typed, without an alert.
    type_field(&mut h, "Saturation", "-20");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(val(&h, id, "saturation"), -20.0);
}

#[test]
fn an_arrow_key_on_a_slider_sets_a_whole_number() {
    let (mut h, id) = open();
    for (label, key) in [("Fuzziness", "fuzziness"), ("Hue", "hue"), ("Saturation", "saturation"), ("Lightness", "lightness")] {
        let before = val(&h, id, key);
        h.query_all_by_role(Role::Slider)
            .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == label))
            .unwrap_or_else(|| panic!("the {label} slider"))
            .focus();
        h.run_steps(2);
        h.key_press(Key::ArrowRight);
        h.run_steps(4);
        let after = val(&h, id, key);
        assert!(after > before && after.fract() == 0.0, "{label}: {before} -> {after}");
    }
}
