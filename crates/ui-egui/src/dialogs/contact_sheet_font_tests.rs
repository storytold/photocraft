//! #13690: Contact Sheet II picks the caption font from a Font list and a Style list of that family's faces, and its
//! size is 4..72 pt with the reference's alerts.

use craft::ui::dialog::{DialogId, HostedAlert, StackDialog};
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use super::contact_sheet_layout_tests::{H, field, image_folder, opened, set};

/// The messages of the open alerts, with the decimal mark written as a point.
fn messages(h: &H) -> Vec<String> {
    let dialogs = &h.state().framework.dialogs;
    dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| dialogs.get_by_id::<HostedAlert>(d.id)?.json_fields()?.get("message").and_then(Value::as_str).map(|m| m.replace(',', ".")))
        .collect()
}

const OUT_OF_RANGE: &str = "A value between 4 and 72 is required. Closest value inserted.";
const NOT_A_NUMBER: &str = "Invalid numeric entry. A value between 4 and 72 is required. Previous value inserted.";

/// The ids of the list row `key` as the open dialog builds it now.
fn choices(h: &H, id: DialogId, key: &str) -> Vec<String> {
    let mut fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    let mut rows = super::rows(h.state());
    super::size_bounds(&mut rows, &fields);
    super::follow_font(&mut rows, &mut fields);
    let row = rows.into_iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a {key} row"));
    let ParamKind::Choice { options, .. } = row.kind else { panic!("{key} is a list") };
    options.into_iter().map(|(id, _)| id).collect()
}

/// A family with more than one face, other than the default, and one of its faces other than Regular.
fn family_with_faces() -> (String, String) {
    crate::type_tool::families()
        .iter()
        .filter(|f| *f != photocraft_text::fonts::DEFAULT_FAMILY)
        .find_map(|f| {
            let styles = crate::type_tool::styles(f);
            let other = styles.iter().find(|s| *s != "Regular")?.clone();
            (styles.len() > 1).then(|| (f.clone(), other))
        })
        .expect("a family with two faces")
}

/// The Font size field.
fn size_field<'a>(h: &'a H) -> egui_kittest::Node<'a> {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Font size");
    h.query_all_by_role(Role::SpinButton).find(named).expect("the Font size field")
}

/// Types `text` over the size and leaves the field with `key`, as a person would. Whole numbers only: the decimal
/// mark is the locale's.
fn type_size(h: &mut H, text: &str, key: egui::Key) {
    size_field(h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(4);
}

fn ok_on_the_alert(h: &mut H) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

#[test]
fn font_lists_the_type_tools_families_and_opens_on_the_default() {
    let (h, id) = opened();
    assert_eq!(field(&h, id, "font"), json!(photocraft_text::fonts::DEFAULT_FAMILY));
    let listed = choices(&h, id, "font");
    assert!(listed.iter().any(|f| f == photocraft_text::fonts::DEFAULT_FAMILY), "the default family is listed");
    for family in crate::type_tool::families().iter() {
        assert!(listed.contains(family), "{family} is listed");
    }
    let mut sorted = listed.clone();
    sorted.sort_by_key(|f| f.to_lowercase());
    assert_eq!(listed, sorted, "by name");
}

#[test]
fn style_lists_the_faces_of_the_family_shown_and_follows_the_font() {
    let (mut h, id) = opened();
    let (family, other) = family_with_faces();
    assert_eq!(choices(&h, id, "fontStyle"), crate::type_tool::styles(photocraft_text::fonts::DEFAULT_FAMILY));
    set(&mut h, id, "font", json!(family));
    assert_eq!(choices(&h, id, "fontStyle"), crate::type_tool::styles(&family));
    set(&mut h, id, "fontStyle", json!(other));
    assert_eq!(field(&h, id, "fontStyle"), json!(other));
    // A style the new family has no face of becomes that family's first.
    set(&mut h, id, "font", json!(photocraft_text::fonts::DEFAULT_FAMILY));
    let styles = crate::type_tool::styles(photocraft_text::fonts::DEFAULT_FAMILY);
    if !styles.contains(&other) {
        let want = if styles.iter().any(|s| s == "Regular") { "Regular".to_owned() } else { styles[0].clone() };
        assert_eq!(field(&h, id, "fontStyle"), json!(want));
    }
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "fontStyle", json!("No Such Face")).is_err(), "not in the list");
}

#[test]
fn ok_sets_the_captions_in_the_chosen_style() {
    let (mut h, id) = opened();
    let (family, other) = family_with_faces();
    let dir = image_folder();
    set(&mut h, id, "input", json!(dir.path().to_string_lossy()));
    set(&mut h, id, "font", json!(family));
    set(&mut h, id, "fontStyle", json!(other));
    // The captions are text layers, which the default flattening would merge.
    set(&mut h, id, "flatten", json!(false));
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(4);
    let sheet = &h.state().session.active().expect("a sheet").doc;
    let captions: Vec<_> = sheet
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Text(t) => Some(t.runs.iter().map(|r| (r.style.font_family.clone(), r.style.font_style.clone())).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!captions.is_empty(), "a caption");
    assert!(captions.iter().all(|(f, s)| (f, s) == (&family, &other)), "{captions:?}");
}

#[test]
fn a_size_past_4_to_72_takes_the_closest_end_with_one_alert() {
    for (typed, kept) in [("2", 4.0), ("0", 4.0), ("100", 72.0)] {
        let (mut h, id) = opened();
        type_size(&mut h, typed, egui::Key::Tab);
        assert_eq!(messages(&h), [OUT_OF_RANGE], "{typed}");
        assert_eq!(field(&h, id, "fontSize"), json!(kept), "{typed}");
        h.run_steps(4);
        assert_eq!(messages(&h).len(), 1, "{typed}: one alert");
        ok_on_the_alert(&mut h);
        assert!(messages(&h).is_empty() && is_open(&h, id), "{typed}: OK closes the alert only");
    }
}

#[test]
fn text_that_is_no_number_puts_the_previous_size_back_with_the_alert() {
    for key in [egui::Key::Tab, egui::Key::Enter] {
        let (mut h, id) = opened();
        type_size(&mut h, "20", egui::Key::Tab);
        assert!(messages(&h).is_empty(), "20 is in range");
        type_size(&mut h, "abc", key);
        assert_eq!(messages(&h), [NOT_A_NUMBER], "{key:?}");
        assert_eq!(field(&h, id, "fontSize"), json!(20.0), "{key:?}: the previous value");
        h.run_steps(4);
        assert_eq!(messages(&h).len(), 1, "{key:?}: one alert");
        ok_on_the_alert(&mut h);
        assert!(is_open(&h, id), "{key:?}: the dialog stays open");
        assert!(size_field(&h).accesskit_node().value().is_some_and(|v| v.starts_with("20")), "{key:?}: the field shows 20 again");
    }
}

#[test]
fn sizes_inside_the_range_are_taken_without_an_alert() {
    for (typed, want) in [("4", 4.0), ("72", 72.0), ("30", 30.0)] {
        let (mut h, id) = opened();
        type_size(&mut h, typed, egui::Key::Tab);
        assert!(messages(&h).is_empty(), "{typed}: {:?}", messages(&h));
        assert_eq!(field(&h, id, "fontSize"), json!(want));
    }
}

/// A fraction was not measured: it stays as typed, as before.
#[test]
fn a_fractional_size_reaches_the_command() {
    let (mut h, id) = opened();
    set(&mut h, id, "fontSize", json!(12.5));
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    assert_eq!(crate::filter_dialog::command_params(super::COMMAND, &fields)["fontSize"], json!(12.5));
}

/// Text that is no number, corrected while the keyboard is still in the field, raises no alert.
#[test]
fn text_corrected_before_leaving_the_field_raises_no_alert() {
    let (mut h, id) = opened();
    size_field(&h).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("abc".into()));
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("30".into()));
    h.run_steps(2);
    assert!(messages(&h).is_empty(), "still typing: {:?}", messages(&h));
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert!(messages(&h).is_empty(), "{:?}", messages(&h));
    assert_eq!(field(&h, id, "fontSize"), json!(30.0));
}

#[test]
fn save_and_load_keep_the_chosen_style() {
    // The font list fills when the app starts, so the dialog opens first.
    let (mut h, id) = opened();
    let (family, other) = family_with_faces();
    set(&mut h, id, "font", json!(family));
    set(&mut h, id, "fontStyle", json!(other));
    let xml = super::settings_text(h.state(), id).expect("the dialog is open");
    set(&mut h, id, "fontStyle", json!(super::first_style(&family)));
    let ctx = h.ctx.clone();
    super::load(h.state_mut(), &ctx, id, "Contact Sheet II.xml", xml.as_bytes());
    h.run_steps(3);
    assert_eq!(field(&h, id, "font"), json!(family), "{xml}");
    assert_eq!(field(&h, id, "fontStyle"), json!(other), "{xml}");
}

/// Automation and Load… go through the same 4..72 pt as typing (CodeRabbit on #22429): a number past it takes the
/// closest end, a fraction inside it stays, and a value that is no number is refused and keeps the previous size.
#[test]
fn a_size_set_from_outside_stays_in_4_to_72() {
    let (mut h, id) = opened();
    for (value, kept) in [(json!(100), 72.0), (json!(2), 4.0), (json!(-5.5), 4.0), (json!(12.5), 12.5), (json!(72), 72.0)] {
        set(&mut h, id, "fontSize", value.clone());
        assert_eq!(field(&h, id, "fontSize"), json!(kept), "{value}");
    }
    let ctx = h.ctx.clone();
    for value in [json!("abc"), json!(null), json!(true)] {
        let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "fontSize", value.clone());
        assert!(refused.is_err(), "{value} is refused");
        assert_eq!(field(&h, id, "fontSize"), json!(72.0), "{value}: the previous size stays");
    }
    assert!(messages(&h).is_empty(), "no alert for automation: {:?}", messages(&h));
}

#[test]
fn a_loaded_size_past_4_to_72_takes_the_closest_end() {
    let (mut h, id) = opened();
    set(&mut h, id, "fontSize", json!(30));
    let xml = super::settings_text(h.state(), id).expect("the dialog is open");
    assert!(xml.contains("size=\"30\""), "{xml}");
    let ctx = h.ctx.clone();
    super::load(h.state_mut(), &ctx, id, "Contact Sheet II.xml", xml.replace("size=\"30\"", "size=\"100\"").as_bytes());
    h.run_steps(3);
    assert_eq!(field(&h, id, "fontSize"), json!(72.0), "{xml}");
}
