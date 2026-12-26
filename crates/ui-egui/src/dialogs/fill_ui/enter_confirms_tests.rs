//! #27857: Enter is Fill's OK not only from a text field: the closed Contents, Script and Mode lists and the check box
//! leave it to the dialog. An open list still takes Enter for its entry, Space still ticks the box, and Enter on Cancel
//! cancels.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::*;
use crate::color_picker_ui::testing as picker;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Fill open on Foreground Color (red) over an empty pixel layer, drawn through `dialogs::run` as the window does.
fn harness() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 20, "background": "transparent"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = open(h.state_mut());
    h.run_steps(3);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "contents", json!("foreground")).unwrap();
    h.run_steps(2);
    (h, id)
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

/// Moves the focus with Tab to the control of `role` labelled `label`, as the keyboard does.
fn tab_to(h: &mut H, role: Role, label: &str) {
    for _ in 0..12 {
        if h.get_by_role_and_label(role, label).accesskit_node().is_focused() {
            return;
        }
        press(h, Key::Tab);
    }
    panic!("Tab never reached {label}");
}

fn fields(h: &H, id: DialogId) -> Option<DialogFields> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|dialog| dialog.fields().clone())
}

fn pixel(h: &H) -> [f32; 4] {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(10, 10)
}

#[test]
fn enter_on_a_list_or_the_check_box_fills_and_changes_no_option() {
    for (role, label) in [(Role::ComboBox, "Contents"), (Role::ComboBox, "Mode"), (Role::CheckBox, "Preserve Transparency")] {
        let (mut h, id) = harness();
        tab_to(&mut h, role, label);
        press(&mut h, Key::Enter);
        assert!(fields(&h, id).is_none(), "{label}: Enter closes Fill");
        // A ticked Preserve Transparency would leave the empty layer empty.
        assert_eq!(pixel(&h), [1.0, 0.0, 0.0, 1.0], "{label}: Enter fills with the options as they were");
    }
}

#[test]
fn enter_on_the_script_list_goes_on_with_the_chosen_script() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    for (key, value) in [("contents", json!("pattern")), ("script", json!(true)), ("scriptName", json!("crossWeave"))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
    h.run_steps(2);
    tab_to(&mut h, Role::ComboBox, "Script");
    press(&mut h, Key::Enter);
    assert!(fields(&h, id).is_none(), "Enter closes Fill");
    let top = h.state().framework.dialogs.open_dialogs().pop().and_then(|dialog| dialog.key);
    assert_eq!(top, Some(crate::dialogs::fill_script_ui::key("crossWeave")), "OK opens the dialog of the script as it was chosen");
}

#[test]
fn enter_after_the_picker_fills_with_the_picked_colour() {
    let (mut h, id) = harness();
    h.get_by_role_and_label(Role::ComboBox, "Contents").click();
    h.run_steps(2);
    h.get_by_label("Color…").click();
    h.run_steps(4);
    let color = crate::color_picker_ui::top(h.state()).expect("Color… opens the picker");
    picker::set_color(h.state_mut(), color, "#0000ff");
    h.run_steps(2);
    press(&mut h, Key::Enter);
    assert!(crate::color_picker_ui::top(h.state()).is_none(), "the first Enter closes the picker");
    assert!(fields(&h, id).is_some(), "the first Enter leaves Fill open");
    press(&mut h, Key::Enter);
    assert!(fields(&h, id).is_none(), "the second Enter closes Fill");
    assert_eq!(pixel(&h), [0.0, 0.0, 1.0, 1.0], "the second Enter fills with the picked colour");
}

#[test]
fn enter_in_an_open_list_picks_and_space_ticks_the_box() {
    let (mut h, id) = harness();
    tab_to(&mut h, Role::ComboBox, "Contents");
    press(&mut h, Key::Space);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert_eq!(fields(&h, id).expect("a pick leaves Fill open").text("contents"), Some("background"));
    tab_to(&mut h, Role::CheckBox, "Preserve Transparency");
    press(&mut h, Key::Space);
    assert_eq!(fields(&h, id).expect("Space leaves Fill open").bool("preserveTransparency"), Some(true));
    assert_eq!(pixel(&h)[3], 0.0, "nothing is filled yet");
}

#[test]
fn enter_on_cancel_does_not_fill() {
    let (mut h, id) = harness();
    tab_to(&mut h, Role::Button, "Cancel");
    press(&mut h, Key::Enter);
    assert!(fields(&h, id).is_none(), "Enter on Cancel closes Fill");
    assert_eq!(pixel(&h)[3], 0.0, "Enter on Cancel fills nothing");
}
