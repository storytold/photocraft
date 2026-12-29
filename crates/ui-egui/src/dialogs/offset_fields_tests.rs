//! #31296: Filter > Other > Offset's Horizontal and Vertical fields show their unit and direction
//! (`pixels right`, `pixels down`), format positive values with `+` (`+7`), keep `0` unsigned, and
//! parse a typed `+7` as `7` instead of adding it to the current value.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const OFFSET: &str = "filter.other.offset";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(cmd: &str) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let mut h = h;
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, cmd, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    (h, id)
}

fn spin_value(h: &H, label: &str) -> String {
    h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().value().unwrap_or_default()
}

fn type_in_spin(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.to_owned()));
    }
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn leave_spin_without_typing(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn field_number(h: &H, id: DialogId, key: &str) -> f64 {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("dialog open");
    serde_json::to_value(form.fields()).unwrap()[key].as_f64().unwrap()
}

const H_LABEL: &str = "Horizontal, pixels right";
const V_LABEL: &str = "Vertical, pixels down";

#[test]
fn offset_fields_show_unit_direction_and_explicit_plus() {
    let (mut h, id) = harness(OFFSET);

    // Accessible names always include unit and direction, even when the editor text is cleared.
    assert_eq!(spin_value(&h, H_LABEL), "0 pixels right");
    assert_eq!(spin_value(&h, V_LABEL), "0 pixels down");

    // Empty editor retains the full accessible name.
    h.get_by_role_and_label(Role::SpinButton, H_LABEL).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::SpinButton, H_LABEL).is_some());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);

    type_in_spin(&mut h, H_LABEL, "-0");
    assert_eq!(spin_value(&h, H_LABEL), "0 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 0.0);

    type_in_spin(&mut h, H_LABEL, "7 px");
    assert_eq!(spin_value(&h, H_LABEL), "+7 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 7.0);

    type_in_spin(&mut h, H_LABEL, "7");
    assert_eq!(spin_value(&h, H_LABEL), "+7 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 7.0);

    type_in_spin(&mut h, V_LABEL, "80");
    assert_eq!(spin_value(&h, V_LABEL), "+80 pixels down");
    assert_eq!(field_number(&h, id, "vertical"), 80.0);

    // Leaving +7 without typing keeps 7.
    leave_spin_without_typing(&mut h, H_LABEL);
    assert_eq!(spin_value(&h, H_LABEL), "+7 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 7.0);

    // Typing +7 over another value (e.g. -12) gives 7, not -5.
    type_in_spin(&mut h, H_LABEL, "-12");
    assert_eq!(spin_value(&h, H_LABEL), "-12 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), -12.0);

    type_in_spin(&mut h, H_LABEL, "+7");
    assert_eq!(spin_value(&h, H_LABEL), "+7 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 7.0);

    // Fractional half-pixel inputs round to match the executed displacement.
    type_in_spin(&mut h, H_LABEL, "2.5");
    assert_eq!(spin_value(&h, H_LABEL), "+3 pixels right");
    assert_eq!(field_number(&h, id, "horizontal"), 3.0);

    type_in_spin(&mut h, V_LABEL, "-2.5");
    assert_eq!(spin_value(&h, V_LABEL), "-3 pixels down");
    assert_eq!(field_number(&h, id, "vertical"), -3.0);

    type_in_spin(&mut h, H_LABEL, "7");
    type_in_spin(&mut h, V_LABEL, "80");

    // Confirm OK runs Offset and the next opening still shows +7 pixels right / +80 pixels down.
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    let ran = h.state().session.journal.iter().rfind(|(cmd, _)| cmd == OFFSET).map(|(_, p)| p.clone()).unwrap();
    assert_eq!(ran["horizontal"].as_i64(), Some(7));
    assert_eq!(ran["vertical"].as_i64(), Some(80));
    let reply = crate::menus::invoke(h.state_mut(), &ctx, OFFSET, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id2 = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    assert_eq!(spin_value(&h, H_LABEL), "+7 pixels right");
    assert_eq!(spin_value(&h, V_LABEL), "+80 pixels down");
    assert_eq!(field_number(&h, id2, "horizontal"), 7.0);
    assert_eq!(field_number(&h, id2, "vertical"), 80.0);
}

#[test]
fn other_dialogs_keep_their_plain_sign_and_units() {
    let (mut h, id) = harness("filter.blur.gaussianBlur");
    let label = h.query_all_by_role(Role::SpinButton).find_map(|n| n.accesskit_node().label().filter(|l| l.starts_with("Radius"))).unwrap();
    type_in_spin(&mut h, &label, "7");
    assert_eq!(spin_value(&h, &label), "7 px");
    assert_eq!(field_number(&h, id, "radius"), 7.0);
}
