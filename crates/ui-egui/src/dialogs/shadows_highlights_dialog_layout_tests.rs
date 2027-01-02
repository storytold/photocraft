//! #26567: Shadows/Highlights' compact and expanded forms, switched by Show more options and remembered across
//! openings; the reference's labels and units; whole-number fields that round and clamp what is typed; the non-linear
//! Radius slider; Tab in row order; and OK applying all ten values from the compact form.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const SHOW_MORE: &str = "Show more options";

/// The expanded form's fields, in row order.
const EXPANDED: [&str; 10] = ["Shadows", "Tone", "Radius", "Highlights", "Tone", "Radius", "Color", "Midtone", "Black clip", "White clip"];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
    app.run("edit.fill", json!({"color": "#303030"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn harness() -> H {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(2);
    h
}

fn open(h: &mut H) -> DialogId {
    let id = crate::dialogs::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    id
}

fn cancel(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "Cancel closes the dialog");
}

fn values(h: &H, id: DialogId) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&fields).unwrap()
}

fn val(h: &H, id: DialogId, key: &str) -> f64 {
    values(h, id).get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("{key} is a number"))
}

fn name(node: egui_kittest::kittest::AccessKitNode<'_>) -> String {
    node.label().unwrap_or_default().trim_end_matches(':').trim().to_owned()
}

/// The labels of the number fields shown, top to bottom.
fn field_labels(h: &H) -> Vec<String> {
    let mut fields: Vec<(f32, String)> = h.query_all_by_role(Role::SpinButton).map(|n| (n.rect().min.y, name(n.accesskit_node()))).collect();
    fields.sort_by(|a, b| a.0.total_cmp(&b.0));
    fields.into_iter().map(|(_, label)| label).collect()
}

/// The text the `nth` field labelled `label` shows (the expanded form has two Tone and two Radius fields).
fn shown_nth(h: &H, label: &str, nth: usize) -> String {
    let mut fields: Vec<_> = h.query_all_by_role(Role::SpinButton).filter(|n| name(n.accesskit_node()) == label).collect();
    fields.sort_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y));
    fields.get(nth).unwrap_or_else(|| panic!("field {nth} labelled {label}")).accesskit_node().value().unwrap_or_default()
}

fn shown(h: &H, label: &str) -> String {
    shown_nth(h, label, 0)
}

fn focus(h: &mut H, label: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| name(n.accesskit_node()) == label).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(2);
}

/// Types `input` over the field labelled `label` and leaves it with Tab.
fn type_field(h: &mut H, label: &str, input: &str) {
    focus(h, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn checked(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, SHOW_MORE).accesskit_node().toggled().is_some_and(|t| t != Toggled::False)
}

fn toggle_show_more(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, SHOW_MORE).click();
    h.run_steps(4);
}

fn expanded(h: &mut H) -> DialogId {
    let id = open(h);
    if !checked(h) {
        toggle_show_more(h);
    }
    id
}

#[test]
fn show_more_options_switches_between_the_compact_and_expanded_forms_and_is_remembered() {
    let mut h = harness();
    let id = open(&mut h);
    assert!(!checked(&h), "a first opening shows the compact form");
    assert_eq!(field_labels(&h), ["Shadows", "Highlights"], "the compact form has the two amounts");

    toggle_show_more(&mut h);
    assert!(checked(&h));
    assert_eq!(field_labels(&h), EXPANDED, "the expanded form's rows in the reference's order");
    let checkbox = h.get_by_role_and_label(Role::CheckBox, SHOW_MORE).rect().min.y;
    let white_clip = h.query_all_by_role(Role::SpinButton).find(|n| name(n.accesskit_node()) == "White clip").unwrap().rect().min.y;
    assert!(checkbox > white_clip, "the box moves under the last group");

    // Cancel keeps the state for the next opening, both ways.
    cancel(&mut h, id);
    let id = open(&mut h);
    assert!(checked(&h), "the expanded form is remembered");
    assert_eq!(field_labels(&h), EXPANDED);
    toggle_show_more(&mut h);
    cancel(&mut h, id);
    let id = open(&mut h);
    assert!(!checked(&h), "the compact form is remembered");
    assert_eq!(field_labels(&h), ["Shadows", "Highlights"]);
    cancel(&mut h, id);
}

#[test]
fn fields_show_percent_pixel_and_signed_units() {
    let mut h = harness();
    let _id = expanded(&mut h);
    for (label, nth) in [("Shadows", 0), ("Tone", 0), ("Highlights", 0), ("Tone", 1)] {
        let text = shown_nth(&h, label, nth);
        assert!(text.contains('%'), "{label} {nth} shows a percent: {text:?}");
    }
    for nth in [0, 1] {
        let text = shown_nth(&h, "Radius", nth);
        assert!(text.contains("px"), "Radius {nth} shows pixels: {text:?}");
    }
    // Color opens at +20, Midtone at 0: only a positive value takes the sign.
    assert!(shown(&h, "Color").trim_start().starts_with("+20"), "Color: {:?}", shown(&h, "Color"));
    assert!(!shown(&h, "Midtone").contains('+'), "Midtone 0 has no sign: {:?}", shown(&h, "Midtone"));
    type_field(&mut h, "Midtone", "15");
    assert!(shown(&h, "Midtone").trim_start().starts_with("+15"), "Midtone: {:?}", shown(&h, "Midtone"));
    type_field(&mut h, "Midtone", "-15");
    assert!(shown(&h, "Midtone").trim_start().starts_with("-15"), "Midtone: {:?}", shown(&h, "Midtone"));
}

#[test]
fn whole_number_fields_round_typed_decimals_half_up() {
    let mut h = harness();
    let id = expanded(&mut h);
    type_field(&mut h, "Shadows", "12.7");
    assert_eq!(val(&h, id, "shadowAmount"), 13.0, "12.7 rounds up");
    type_field(&mut h, "Shadows", "12.5");
    assert_eq!(val(&h, id, "shadowAmount"), 13.0, "12.5 rounds half up");
    type_field(&mut h, "Color", "12.4");
    assert_eq!(val(&h, id, "color"), 12.0, "12.4 rounds down");
    assert!(shown(&h, "Color").trim_start().starts_with("+12"), "Color: {:?}", shown(&h, "Color"));
}

#[test]
fn typed_values_past_the_range_take_the_closest_end_and_color_and_midtone_alert() {
    let mut h = harness();
    let id = expanded(&mut h);
    for (label, key, typed, end) in [
        ("Shadows", "shadowAmount", "999", 100.0),
        ("Shadows", "shadowAmount", "-999", 0.0),
        ("Radius", "shadowRadius", "9999", 2500.0),
        ("Color", "color", "999", 100.0),
        ("Midtone", "midtone", "-999", -100.0),
    ] {
        type_field(&mut h, label, "50");
        assert_eq!(val(&h, id, key), 50.0, "{label}: a value in range is taken as it is");
        assert!(alerts(&h).is_empty(), "{label}: a value in range raises no alert: {:?}", alerts(&h));
        type_field(&mut h, label, typed);
        assert_eq!(val(&h, id, key), end, "{label} {typed}");
        if ["Color", "Midtone"].contains(&label) {
            assert_eq!(alerts(&h).len(), 1, "{label} {typed}: one range alert: {:?}", alerts(&h));
        }
        // The alert is closed, so the next field takes its click.
        if let Some(alert) = h.state().framework.dialogs.stack().top().filter(|top| *top != id) {
            crate::dialogs::testing::confirm(h.state_mut(), alert).unwrap();
            h.run_steps(4);
        }
    }
}

#[test]
fn the_radius_slider_is_non_linear_and_round_trips() {
    let mut app = app();
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    let rows = crate::dialogs::filter_dialog::params(&mut app, COMMAND, spec.params);
    for key in ["shadowRadius", "highlightRadius"] {
        let row = rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a {key} row"));
        let &ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("{key} is a slider row") };
        let range = min..=max;
        let linear = (30.0 - min) / (max - min);
        let at_30 = scale.position(&range, 30.0);
        // The reference: 30 px near 17 % of the track, far right of the 1 % a linear track gives it.
        assert!((0.12..=0.22).contains(&at_30), "{key}: 30 px at {at_30}");
        assert!(at_30 > 5.0 * linear, "{key}: 30 px at {at_30}, linear {linear}");
        assert!((scale.position(&range, max) - 1.0).abs() < 1e-9, "{key}: the end of the range is the end of the track");
        for v in [0.0, 1.0, 13.0, 25.0, 30.0, 250.0, 1000.0, 2500.0] {
            let back = scale.value_at(&range, scale.position(&range, v));
            assert!((back - v).abs() < 1e-6, "{key}: {v} comes back as {back}");
        }
    }
}

#[test]
fn tab_moves_through_the_fields_in_row_order_and_the_box_works_by_keyboard() {
    let mut h = harness();
    let id = expanded(&mut h);
    focus(&mut h, "Shadows");
    let mut order = vec!["Shadows".to_owned()];
    // Each row may hold a slider stop besides its field; count only the fields.
    for _ in 0..40 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        let focused = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().is_focused()).map(|n| name(n.accesskit_node()));
        if let Some(label) = focused
            && order.last() != Some(&label)
        {
            order.push(label);
        }
        if h.get_by_role_and_label(Role::CheckBox, SHOW_MORE).accesskit_node().is_focused() {
            break;
        }
    }
    assert_eq!(order, EXPANDED, "Tab visits the fields in row order");
    assert!(h.get_by_role_and_label(Role::CheckBox, SHOW_MORE).accesskit_node().is_focused(), "Tab reaches the box");
    h.key_press(Key::Space);
    h.run_steps(4);
    assert!(!checked(&h), "Space unchecks the box");
    assert_eq!(field_labels(&h), ["Shadows", "Highlights"]);
    cancel(&mut h, id);
}

#[test]
fn ok_from_the_compact_form_applies_all_ten_values() {
    let mut h = harness();
    let id = expanded(&mut h);
    type_field(&mut h, "Color", "-30");
    type_field(&mut h, "Midtone", "40");
    type_field(&mut h, "Shadows", "60");
    toggle_show_more(&mut h);
    assert_eq!(field_labels(&h), ["Shadows", "Highlights"]);

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let (command, applied) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(command, COMMAND);
    for key in
        ["shadowAmount", "shadowTone", "shadowRadius", "highlightAmount", "highlightTone", "highlightRadius", "color", "midtone", "blackClip", "whiteClip"]
    {
        assert!(applied.get(key).is_some_and(Value::is_number), "OK applies {key}: {applied}");
    }
    assert_eq!(applied["color"].as_f64(), Some(-30.0), "the hidden Color row's value: {applied}");
    assert_eq!(applied["midtone"].as_f64(), Some(40.0), "the hidden Midtone row's value: {applied}");
    assert_eq!(applied["shadowAmount"].as_f64(), Some(60.0));
    assert!(applied.get(super::SHOW_MORE).is_none(), "the box is not a command param: {applied}");
}

/// Sets `key` as `ui.dialog.set` does.
fn set(h: &mut H, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    h.run_steps(4);
    set
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn automation_reaches_the_hidden_rows_by_setting_show_more_options() {
    let mut h = harness();
    let id = open(&mut h);
    assert!(set(&mut h, id, "shadowTone", json!(40)).is_err(), "a row the compact form hides is not settable");
    assert!(set(&mut h, id, super::SHOW_MORE, json!("yes")).is_err(), "the box takes true or false");
    assert!(!checked(&h));

    set(&mut h, id, super::SHOW_MORE, json!(true)).unwrap();
    assert!(checked(&h));
    assert_eq!(field_labels(&h), EXPANDED, "a set box shows the expanded form's rows");
    set(&mut h, id, "shadowTone", json!(40)).unwrap();
    set(&mut h, id, "midtone", json!(-40)).unwrap();
    assert_eq!(val(&h, id, "shadowTone"), 40.0);
    assert_eq!(val(&h, id, "midtone"), -40.0);

    // A set box is remembered as a clicked one is.
    cancel(&mut h, id);
    let id = open(&mut h);
    assert!(checked(&h), "the form automation left is remembered");
    cancel(&mut h, id);
}

#[test]
fn color_and_midtone_refuse_set_values_that_are_not_numbers_in_range() {
    let mut h = harness();
    let id = expanded(&mut h);
    for key in ["color", "midtone"] {
        let before = val(&h, id, key);
        for bad in [json!("abc"), json!(999), json!(-100.5), Value::Null, json!(true)] {
            assert!(set(&mut h, id, key, bad.clone()).is_err(), "{key} refuses {bad}");
            assert_eq!(val(&h, id, key), before, "{key} keeps its value after {bad}");
        }
    }
    // A fraction in range is kept as the whole number the field shows.
    set(&mut h, id, "color", json!(12.7)).unwrap();
    assert_eq!(val(&h, id, "color"), 13.0);
    assert!(shown(&h, "Color").trim_start().starts_with("+13"), "Color: {:?}", shown(&h, "Color"));
}

#[test]
fn a_recorded_step_with_hidden_row_values_opens_expanded_and_keeps_them() {
    let mut h = harness();
    let id = open(&mut h);
    assert!(!checked(&h), "the remembered form is compact");
    cancel(&mut h, id);

    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &json!({"shadowTone": 40, "color": -30})).unwrap();
    h.run_steps(4);
    assert!(checked(&h), "the step's hidden rows are shown");
    let applied = crate::dialogs::filter_dialog::command_params(COMMAND, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields());
    assert_eq!(applied["shadowTone"].as_f64(), Some(40.0), "{applied}");
    assert_eq!(applied["color"].as_f64(), Some(-30.0), "{applied}");
    cancel(&mut h, id);

    // A step with only the two amounts leaves the remembered form as it was.
    let _ = crate::dialogs::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(checked(&h), "the form the recorded step showed is remembered");
}

#[test]
fn a_set_box_is_remembered_when_the_dialog_closes_before_it_is_drawn_again() {
    let mut h = harness();
    let id = open(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, super::SHOW_MORE, json!(true)).unwrap();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(4);
    let id = open(&mut h);
    assert!(checked(&h), "the form set just before Cancel is remembered");
    cancel(&mut h, id);
}

#[test]
fn a_smart_filter_edit_rounds_a_recorded_color_and_midtone_to_the_whole_numbers_shown() {
    let mut h = harness();
    let recorded = json!({"color": 33.5, "midtone": -12.4}).as_object().cloned().unwrap();
    let id = crate::dialogs::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, &recorded, Value::Null).unwrap();
    h.run_steps(4);
    assert_eq!(val(&h, id, "color"), 34.0);
    assert_eq!(val(&h, id, "midtone"), -12.0);
    cancel(&mut h, id);
}

#[test]
fn reset_restores_the_remembered_form_with_the_box() {
    let mut h = harness();
    let id = open(&mut h);
    toggle_show_more(&mut h);
    assert!(checked(&h));
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.reset_by_id(&ctx, id), "Reset has the box to restore");
    h.run_steps(4);
    assert!(!checked(&h), "Reset shows the form the dialog opened with");
    cancel(&mut h, id);
    let id = open(&mut h);
    assert!(!checked(&h), "the next opening shows the form as it was last left");
    cancel(&mut h, id);
}
