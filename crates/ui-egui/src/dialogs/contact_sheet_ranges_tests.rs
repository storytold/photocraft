//! #13691: Contact Sheet II holds Width, Height, Resolution, Columns and Rows to the reference application's ranges.

use craft::ui::dialog::{HostedAlert, StackDialog};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::contact_sheet_layout_tests::{H, field, opened, set};

/// The messages of the open alerts.
fn messages(h: &H) -> Vec<String> {
    let dialogs = &h.state().framework.dialogs;
    dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?.get("message").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// The number field labelled `label`.
fn spin<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    let found = h.query_all_by_role(Role::SpinButton).find(named);
    found
        .unwrap_or_else(|| panic!("no {label} field among {:?}", h.query_all_by_role(Role::SpinButton).map(|n| n.accesskit_node().label()).collect::<Vec<_>>()))
}

/// Types `text` over the field's number and leaves it with Tab, as a person would. The texts are whole numbers: the
/// decimal mark is the locale's.
fn type_in(h: &mut H, label: &str, text: &str) {
    spin(h, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The alert past the range `low..high`, with the decimal mark written as a point.
fn alert(low: &str, high: &str) -> String {
    format!("A value between {low} and {high} is required. Closest value inserted.")
}

/// The messages with the decimal mark written as a point, whatever the locale's.
fn shown(h: &H) -> Vec<String> {
    messages(h).into_iter().map(|m| m.replace(',', ".")).collect()
}

/// Clicks OK on the alert, not on the dialog under it.
fn ok_on_the_alert(h: &mut H) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
}

fn approx(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|v| (v - want).abs() < 1e-6)
}

#[test]
fn a_value_past_a_range_takes_the_closest_end_with_one_alert() {
    let cases: [(&str, &str, &str, &str, f64, String); 10] = [
        ("pixels", "Width", "width", "50", 100.0, alert("100", "29000")),
        ("pixels", "Height", "height", "50000", 29_000.0, alert("100", "29000")),
        ("pixels", "Width", "width", "-3", 100.0, alert("100", "29000")),
        ("inches", "Width", "width", "0", 0.333, alert("0.333", "96.667")),
        ("inches", "Height", "height", "200", 96.667, alert("0.333", "96.667")),
        ("inches", "Resolution", "resolution", "10", 35.0, alert("35", "1200")),
        ("inches", "Resolution", "resolution", "5000", 1200.0, alert("35", "1200")),
        ("inches", "Columns", "columns", "0", 1.0, alert("1", "100")),
        ("inches", "Rows", "rows", "500", 100.0, alert("1", "100")),
        ("inches", "Rows", "rows", "-2", 1.0, alert("1", "100")),
    ];
    for (units, label, key, typed, kept, message) in cases {
        let (mut h, id) = opened();
        set(&mut h, id, "units", json!(units));
        set(&mut h, id, "resolution.unit", json!("in"));
        type_in(&mut h, label, typed);
        let what = format!("{label} {typed} ({units})");
        assert_eq!(shown(&h), std::slice::from_ref(&message), "{what}");
        assert!(approx(&field(&h, id, key), kept), "{what}: kept {}", field(&h, id, key));
        h.run_steps(4);
        assert_eq!(messages(&h).len(), 1, "{what}: one alert, not one per frame");
        ok_on_the_alert(&mut h);
        assert!(messages(&h).is_empty(), "{what}: OK closes the alert");
        assert!(h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id), "{what}: the dialog stays open");
        // The same value again leaves the field as it was and still says so.
        type_in(&mut h, label, typed);
        assert_eq!(shown(&h), [message], "{what}, typed again");
    }
}

#[test]
fn the_resolution_in_pixels_per_cm_words_its_range_in_that_unit() {
    let (mut h, id) = opened();
    set(&mut h, id, "resolution.unit", json!("cm"));
    type_in(&mut h, "Resolution", "1");
    assert_eq!(shown(&h), [alert("13.78", "472.441")]);
    assert!(approx(&field(&h, id, "resolution"), 35.0), "kept as 35 pixels/inch: {}", field(&h, id, "resolution"));
}

#[test]
fn values_inside_the_ranges_are_taken_as_typed_without_an_alert() {
    for (units, label, key, typed, want) in [
        ("pixels", "Width", "width", "100", 100.0),
        ("pixels", "Height", "height", "29000", 29_000.0),
        ("pixels", "Width", "width", "1234", 1234.0),
        ("inches", "Width", "width", "12", 12.0),
        ("inches", "Height", "height", "96", 96.0),
        ("inches", "Resolution", "resolution", "35", 35.0),
        ("inches", "Resolution", "resolution", "1200", 1200.0),
        ("inches", "Columns", "columns", "1", 1.0),
        ("inches", "Rows", "rows", "100", 100.0),
    ] {
        let (mut h, id) = opened();
        set(&mut h, id, "units", json!(units));
        set(&mut h, id, "resolution.unit", json!("in"));
        type_in(&mut h, label, typed);
        assert!(messages(&h).is_empty(), "{label} {typed} ({units}): {:?}", messages(&h));
        assert!(approx(&field(&h, id, key), want), "{label} {typed} ({units}): {}", field(&h, id, key));
    }
}

/// `v` written with the locale's decimal mark, as a person would type it.
fn typed(h: &H, v: f64) -> String {
    craft::ui::runtime::env::Env::of_root(&h.ctx).units().number_ungrouped(v, 0..=3)
}

/// The ends the reference writes in its alerts are inside the range: typed, they are taken without an alert.
#[test]
fn the_written_ends_are_taken_as_typed_without_an_alert() {
    for (units, per_cm, label, key, end, stored) in [
        ("inches", false, "Width", "width", 0.333, 0.333),
        ("inches", false, "Height", "height", 96.667, 96.667),
        ("inches", true, "Resolution", "resolution", 472.441, 472.441 * 2.54),
        ("inches", true, "Resolution", "resolution", 13.78, 13.78 * 2.54),
    ] {
        let (mut h, id) = opened();
        set(&mut h, id, "units", json!(units));
        set(&mut h, id, "resolution.unit", json!("in"));
        if per_cm {
            set(&mut h, id, "resolution.unit", json!("cm"));
        }
        let text = typed(&h, end);
        type_in(&mut h, label, &text);
        let what = format!("{label} {text} ({units}, per cm {per_cm})");
        assert!(messages(&h).is_empty(), "{what}: {:?}", messages(&h));
        let kept = field(&h, id, key).as_f64().unwrap_or(f64::NAN);
        assert!((kept - stored).abs() < 1e-3, "{what}: kept {kept}");
    }
}

/// The reference's limits in cm were not measured: Width and Height keep the form's own range there.
#[test]
fn centimetres_keep_the_size_range_of_before() {
    let (mut h, id) = opened();
    set(&mut h, id, "units", json!("cm"));
    type_in(&mut h, "Width", "500");
    assert!(messages(&h).is_empty(), "{:?}", messages(&h));
    assert!(approx(&field(&h, id, "width"), 500.0), "{}", field(&h, id, "width"));
}

#[test]
fn the_size_range_follows_the_units_list() {
    let rows = |units: &str| {
        let mut rows = super::build(&Value::Null);
        let mut fields = craft::ui::patterns::form_dialogs::DialogFields::new();
        fields.set("units", units.to_owned());
        super::size_bounds(&mut rows, &fields);
        rows.into_iter()
            .filter(|row| row.key == "width" || row.key == "height")
            .map(|row| match row.kind {
                craft::ui::patterns::form_dialogs::ParamKind::Number { min, max, .. } => (min, max),
                _ => panic!("{} is a number row", row.key),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(rows("pixels"), [(Some(100.0), Some(29_000.0)); 2]);
    assert_eq!(rows("inches"), [(Some(0.333), Some(96.667)); 2], "the ends as the reference shows them");
    assert_eq!(rows("cm"), [(Some(0.0), Some(300_000.0)); 2], "not measured: as before");
}

/// A range alert from an edit of a field outside the five (one with a range of its own) keeps the form's wording, even
/// with one of the five at an end.
#[test]
fn an_edit_of_another_field_keeps_the_forms_alert() {
    let (h, _) = opened();
    let mut fields = craft::ui::patterns::form_dialogs::DialogFields::new();
    fields.set("units", "inches".to_owned());
    fields.set("columns", craft::ui::patterns::form_dialogs::FieldValue::Number(1.0));
    assert_eq!(super::range_message(&h.ctx, &fields, &["fontSize".to_owned()]), None);
    let unchanged = super::range_message(&h.ctx, &fields, &[]).map(|m| m.replace(',', "."));
    assert_eq!(unchanged, Some(alert("1", "100")), "a commit that changed nothing still finds the field at an end");
}
