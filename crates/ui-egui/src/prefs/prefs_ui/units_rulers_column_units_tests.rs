//! Edit › Preferences › Units & Rulers › Column Size (#26005): Width and Gutter each have a unit of their own, which
//! converts the number, while the stored value stays in points.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{ColumnUnit, UnitsAndRulers};
use serde_json::{Value, json};

use super::{apply_window, save_preferences};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;
type Files = std::sync::Arc<craft::settings::testing::MemoryFiles>;

fn window_on(files: &Files, values: Value) -> H {
    super::tests::prefs_harness(files, "unitsAndRulers", egui::vec2(1280.0, 800.0), move |app| {
        app.session.execute("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        if values.as_object().is_some_and(|values| !values.is_empty()) {
            app.session.execute("prefs.set", json!({ "values": values })).unwrap();
        }
    })
}

fn window(values: Value) -> H {
    let (_, files) = super::tests::app_with_store();
    window_on(&files, values)
}

/// The number as shown, with a decimal point whatever the system's language writes.
fn number(h: &H, label: &str) -> String {
    h.query_all_by_role(Role::SpinButton)
        .map(|node| node.accesskit_node())
        .find(|node| node.label().is_some_and(|name| name.trim_end_matches(':') == label))
        .and_then(|node| node.value())
        .unwrap_or_else(|| panic!("no number field {label}"))
        .replace(',', ".")
}

fn unit(h: &H, label: &str) -> String {
    h.get_by_role_and_label(Role::ComboBox, label).accesskit_node().value().unwrap_or_default()
}

/// Width and Gutter as the page shows them, each with its unit.
fn shown(h: &H) -> [(String, String); 2] {
    [("Width", "Width Unit"), ("Gutter", "Gutter Unit")].map(|(field, select)| (number(h, field), unit(h, select)))
}

fn row(number: &str, unit: &str) -> (String, String) {
    (number.into(), unit.into())
}

fn pick(h: &mut H, select: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, select).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

fn type_width(h: &mut H, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == "Width"))
        .expect("the Width field")
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn stored(h: &H) -> UnitsAndRulers {
    h.state().session.prefs().units_and_rulers.clone()
}

#[test]
fn each_field_lists_its_units_and_changes_alone() {
    let mut h = window(json!({}));
    assert_eq!(shown(&h), [row("180", "Points"), row("12", "Points")]);
    for select in ["Width Unit", "Gutter Unit"] {
        h.get_by_role_and_label(Role::ComboBox, select).click();
        h.run_steps(4);
        let mut entries: Vec<(f32, String)> =
            h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
        entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        let entries: Vec<&str> = entries.iter().map(|(_, label)| label.as_str()).collect();
        assert_eq!(entries, ["Inches", "Centimeters", "Millimeters", "Points", "Picas"], "{select}");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
    }
    pick(&mut h, "Width Unit", "Inches");
    assert_eq!(shown(&h), [row("2.5", "Inches"), row("12", "Points")]);
    pick(&mut h, "Gutter Unit", "Picas");
    assert_eq!(shown(&h), [row("2.5", "Inches"), row("1", "Picas")]);
}

/// The measured conversions, with the places each unit shows.
#[test]
fn a_new_unit_converts_and_rounds_the_number() {
    let mut h = window(json!({"unitsAndRulers.gutter": 11.99927}));
    pick(&mut h, "Width Unit", "Centimeters");
    pick(&mut h, "Gutter Unit", "Centimeters");
    assert_eq!(shown(&h), [row("6.35", "Centimeters"), row("0.42", "Centimeters")]);
    apply_window(h.state_mut()).unwrap();
    // 0.42 cm, not the 11.99927 points it came from.
    assert!((stored(&h).gutter - 11.906).abs() < 0.001, "{}", stored(&h).gutter);

    pick(&mut h, "Width Unit", "Points");
    pick(&mut h, "Gutter Unit", "Points");
    assert_eq!(shown(&h), [row("180", "Points"), row("11.9", "Points")]);
    type_width(&mut h, "100");
    pick(&mut h, "Width Unit", "Inches");
    assert_eq!(number(&h, "Width"), "1.389");
}

#[test]
fn width_keeps_to_the_limits_of_its_unit() {
    let alerts = |h: &H| -> Vec<String> {
        h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
    };
    let mut h = window(json!({"unitsAndRulers.columnWidth": 600}));
    pick(&mut h, "Width Unit", "Inches");
    assert_eq!(number(&h, "Width"), "8", "600 points are more than 8 inches");
    pick(&mut h, "Width Unit", "Centimeters");
    assert_eq!(number(&h, "Width"), "20", "8 inches are more than 20 centimeters");
    assert!(alerts(&h).is_empty(), "a new unit clamps without an alert");

    for (unit, high) in [("Inches", "8"), ("Millimeters", "200"), ("Picas", "50"), ("Points", "600")] {
        pick(&mut h, "Width Unit", unit);
        type_width(&mut h, "9999");
        let messages = alerts(&h);
        assert!(messages.len() == 1 && messages[0].contains(&format!(" {high} ")), "{unit}: {messages:?}");
        h.get_by_role_and_label(Role::AlertDialog, "Preferences").get_by_label("OK").click();
        h.run_steps(4);
        assert_eq!(number(&h, "Width"), high, "{unit}");
    }
}

/// 8 inches at 72.27 points per inch are more than 8 inches at 72.
#[test]
fn a_new_point_size_keeps_width_within_its_unit() {
    let mut h = window(json!({"unitsAndRulers.pointSize": "traditional", "unitsAndRulers.columnWidth": 600}));
    pick(&mut h, "Width Unit", "Inches");
    assert_eq!(number(&h, "Width"), "8");
    h.get_by_role_and_label(Role::RadioButton, "PostScript (72 points/inch)").click();
    h.run_steps(4);
    assert_eq!(number(&h, "Width"), "8");
    apply_window(h.state_mut()).unwrap();
    assert!((stored(&h).column_width - 576.0).abs() < 0.001, "{}", stored(&h).column_width);
}

/// Every limit a field shows can be stored: the engine refuses points outside its own range.
#[test]
fn the_ends_of_every_unit_can_be_applied() {
    for unit in ["Inches", "Centimeters", "Millimeters", "Picas"] {
        for points in [0.1, 600.0] {
            let mut h = window(json!({"unitsAndRulers.columnWidth": points, "unitsAndRulers.gutter": points}));
            pick(&mut h, "Width Unit", unit);
            pick(&mut h, "Gutter Unit", unit);
            let before = shown(&h);
            apply_window(h.state_mut()).unwrap_or_else(|e| panic!("{points} points in {unit}: {e}"));
            h.run_steps(4);
            assert_eq!(shown(&h), before, "{points} points in {unit}");
        }
    }
}

#[test]
fn the_units_are_kept_and_the_values_stay_in_points() {
    let (_, files) = super::tests::app_with_store();
    let mut h = window_on(&files, json!({}));
    pick(&mut h, "Width Unit", "Inches");
    pick(&mut h, "Gutter Unit", "Millimeters");
    assert_eq!(stored(&h), UnitsAndRulers::default(), "nothing is stored before the edits are applied");
    apply_window(h.state_mut()).unwrap();
    let saved = stored(&h);
    assert_eq!((saved.column_width, saved.column_width_unit, saved.gutter_unit), (180.0, ColumnUnit::Inches, ColumnUnit::Millimeters));
    // 12 points are 4.23 mm as shown.
    assert!((saved.gutter - 12.0).abs() < 0.02, "{}", saved.gutter);
    save_preferences(h.state_mut()).unwrap();

    let reopened = window_on(&files, json!({}));
    assert_eq!(shown(&reopened), [row("2.5", "Inches"), row("4.23", "Millimeters")]);
}
