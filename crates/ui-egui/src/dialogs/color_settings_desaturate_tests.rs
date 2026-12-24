//! #14244: Color Settings' Desaturate Monitor Colors By is a checkbox (off by default) with a 0 to
//! 100 field (20 by default) and "%" beside it, in Advanced Controls. Typing in the field checks
//! the box. 150 and -5 alert "An integer between 0 and 100 is required. Closest value inserted."
//! and put in 100 and 0; 12.6 becomes 13 without one; an empty field puts back its value. The field
//! has the keyboard focus when the dialog opens. The engine side is
//! `crates/engine-core/src/color_settings_desaturate_tests.rs`.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::color_cmds::{ColorExt, ColorSettings};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "edit.colorSettings";
const BOX: &str = "Desaturate Monitor Colors By";
const ALERT: &str = "An integer between 0 and 100 is required. Closest value inserted.";

type H = Harness<'static, Box<PhotocraftApp>>;

/// Color Settings holding `settings`, opened from the menu and shown through `dialogs::run`.
fn dialog(settings: ColorSettings) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.color_mut().settings = settings;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 1100.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    (h, id)
}

fn fields(h: &H, id: DialogId) -> Value {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Color Settings is open");
    serde_json::to_value(form.fields()).unwrap()
}

/// The box and the field.
fn shown(h: &H, id: DialogId) -> (bool, i64) {
    let f = fields(h, id);
    (f["desaturateMonitorColorsOn"].as_bool().expect("the box"), f["desaturateMonitorColors"].as_f64().expect("the field").round() as i64)
}

fn checked(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, BOX).accesskit_node().toggled() == Some(Toggled::True)
}

/// The field, on the checkbox's line.
fn field(h: &H) -> egui_kittest::Node<'_> {
    let line = h.get_by_role_and_label(Role::CheckBox, BOX).rect();
    let field = h.get_by_role_and_label(Role::SpinButton, BOX);
    let at = field.rect().center();
    assert!(at.y > line.top() - 4.0 && at.y < line.bottom() + 4.0 && at.x > line.right(), "the field is beside the checkbox");
    field
}

/// `number` written with the decimal mark the fields read on this system.
fn local(number: &str) -> String {
    let mark = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    number.replace('.', &mark.to_string())
}

/// Types `text` over the field's value, then leaves it with Tab.
fn type_into(h: &mut H, text: &str) {
    field(h).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(local(text)));
    }
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn close_alert(h: &mut H) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
}

fn confirm(h: &mut H, id: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(2);
}

#[test]
fn a_checkbox_off_by_default_with_20_percent_beside_it_in_advanced_controls() {
    let (h, id) = dialog(ColorSettings::default());
    assert!(!checked(&h), "off by default");
    assert_eq!(shown(&h, id), (false, 20));
    assert_eq!(field(&h).accesskit_node().numeric_value(), Some(20.0), "20 in the field");
    let field_at = field(&h).rect();
    let percent = h.query_all_by_label("%").map(|n| n.rect()).find(|r| (r.center().y - field_at.center().y).abs() < 6.0 && r.left() >= field_at.right() - 1.0);
    assert!(percent.is_some(), "\"%\" stands after the field");
    // In Advanced Controls, above Blend Text Colors Using Gamma.
    let group = h.query_all_by_label("Advanced Controls").next().expect("the group heading").rect();
    let gamma = h.get_by_role_and_label(Role::CheckBox, "Blend Text Colors Using Gamma").rect();
    let desaturate = h.get_by_role_and_label(Role::CheckBox, BOX).rect();
    assert!(desaturate.top() > group.top() && desaturate.top() < gamma.top(), "the group's first control");
}

#[test]
fn the_field_has_the_focus_when_the_dialog_opens() {
    let (h, _) = dialog(ColorSettings::default());
    assert!(field(&h).accesskit_node().is_focused(), "the Desaturate field is focused");
}

#[test]
fn typing_checks_the_box_and_ok_stores_both() {
    let (mut h, id) = dialog(ColorSettings::default());
    type_into(&mut h, "35");
    assert_eq!(shown(&h, id), (true, 35));
    assert!(checked(&h));
    confirm(&mut h, id);
    let c = &h.state().session.color().settings;
    assert_eq!((c.desaturate_monitor_colors, c.desaturate_monitor_colors_on), (35, true));
    assert!((c.monitor_desaturation() - 0.35).abs() < 1e-6);

    // Reopened, unchecked: the value stays and the display is plain again.
    let (mut h, id) = dialog(c.clone());
    assert_eq!(shown(&h, id), (true, 35));
    h.get_by_role_and_label(Role::CheckBox, BOX).click();
    h.run_steps(4);
    assert_eq!(shown(&h, id), (false, 35));
    confirm(&mut h, id);
    let c = &h.state().session.color().settings;
    assert_eq!((c.desaturate_monitor_colors, c.desaturate_monitor_colors_on), (35, false));
    assert_eq!(c.monitor_desaturation(), 0.0);
}

#[test]
fn out_of_range_alerts_and_puts_in_the_closest_value() {
    for (typed, closest) in [("150", 100), ("-5", 0)] {
        let (mut h, id) = dialog(ColorSettings::default());
        type_into(&mut h, typed);
        assert_eq!(alerts(&h), [ALERT.to_owned()], "{typed}");
        assert_eq!(shown(&h, id), (true, closest), "{typed}");
        close_alert(&mut h);
        assert!(alerts(&h).is_empty(), "{typed}: OK closes the alert");
        assert_eq!(shown(&h, id).1, closest, "{typed}: the closest value stays");
    }
}

#[test]
fn a_fraction_rounds_without_an_alert() {
    let (mut h, id) = dialog(ColorSettings::default());
    type_into(&mut h, "12.6");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(shown(&h, id), (true, 13));
    confirm(&mut h, id);
    assert_eq!(h.state().session.color().settings.desaturate_monitor_colors, 13);
}

#[test]
fn an_empty_field_puts_back_its_value() {
    let (mut h, id) = dialog(ColorSettings { desaturate_monitor_colors: 40, ..ColorSettings::default() });
    type_into(&mut h, "");
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(shown(&h, id), (false, 40));
}
