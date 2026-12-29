//! #29053: choosing Custom… in the Indexed Color dialog's Matte list opens "Color Picker (Matte Color)" at once, at
//! white the first time whatever the foreground colour. Cancel preserves the Matte and its history, and OK applies
//! Custom… and its colour in one step. Automation still sets `matte` to `custom` with `matteColor` and opens no picker.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::filter_dialog::open;
use crate::PhotocraftApp;
use crate::color_picker_ui::{testing as picker, title_for};
use crate::dialogs::testing::{cancel, confirm};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 2 x 1 32-bit document whose left pixel is red at 75 % and whose right pixel is clear, with a black foreground.
fn app() -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 2, "height": 1, "depth": 32, "background": "transparent"})).unwrap();
    session
        .edit("fixture", |doc, active| {
            let bounds = doc.bounds();
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(bounds, &[1.0, 0.0, 0.0, 0.75, 0.0, 0.0, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
    session.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    PhotocraftApp::new(session, crate::Services::default())
}

fn harness() -> H {
    let app = app();
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn open_indexed(h: &mut H) -> DialogId {
    let id = open(h.state_mut(), "image.mode.indexedColor").unwrap();
    h.run_steps(3);
    set(h, id, "palette", json!("exact"));
    id
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Indexed Color is open").fields().clone()
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(2);
}

/// Opens the Matte list, which shows `shown`, and chooses `entry` in it, as clicks do; returns the picker that opened.
fn choose_matte(h: &mut H, shown: &str, entry: &str) -> Option<DialogId> {
    h.query_all_by_role(Role::ComboBox).find(|node| node.value().as_deref() == Some(shown)).expect("Matte list").click();
    h.run_steps(2);
    h.get_by_label(entry).click();
    h.run_steps(4);
    crate::color_picker_ui::top(h.state())
}

fn edge(h: &H) -> [f32; 4] {
    h.state().session.active().unwrap().doc.layers[0].surface().unwrap().rgba(0, 0)
}

#[test]
fn custom_opens_the_matte_color_picker_at_white() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    let picker_id = choose_matte(&mut h, "None", "Custom…").expect("Custom… opens the Color Picker at once");
    assert!(h.query_all_by_label(&title_for(tl!("Matte Color"))).next().is_some(), "titled Color Picker (Matte Color)");
    let start = picker::current(h.state(), picker_id).expect("the picker shows a colour").color.to_rgb_array();
    assert_eq!(start, [1.0, 1.0, 1.0], "white the first time, though the foreground is black");
    assert_eq!(fields(&h, id).text("matte"), Some("none"), "the Matte choice waits for the picker to be confirmed");
}

#[test]
fn cancel_puts_back_the_matte_chosen_before() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none(), "a named matte opens no picker");
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert!(crate::color_picker_ui::top(h.state()).is_none(), "Cancel closes the picker");
    assert_eq!(fields(&h, id).text("matte"), Some("gray"), "the Matte chosen before is back");
    assert!(h.query_all_by_role(Role::ComboBox).any(|node| node.value().as_deref() == Some("50% Gray")), "the list shows it");
}

#[test]
fn the_list_and_the_swatch_show_custom_while_its_picker_is_open() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none());
    assert!(h.query_all_by_label("Matte Color").next().is_none(), "a named Matte has no colour row");
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"), "the dialog's values wait for the picker's OK");
    assert!(h.query_all_by_role(Role::ComboBox).any(|node| node.value().as_deref() == Some("Custom…")), "the list shows Custom…");
    assert!(h.query_all_by_label("Matte Color").next().is_some(), "the colour row shows while the picker is open");
    let live = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().previewed_colors().iter().any(|(key, _)| key == "matteColor");
    assert!(live, "the swatch follows the picker's colour");

    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert!(h.query_all_by_role(Role::ComboBox).any(|node| node.value().as_deref() == Some("50% Gray")), "Cancel puts the list back");
    assert!(h.query_all_by_label("Matte Color").next().is_none(), "and hides the colour row again");
    assert_eq!(fields(&h, id).text("matte"), Some("gray"));

    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens again");
    confirm(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("custom"));
    assert!(h.query_all_by_label("Matte Color").next().is_some(), "OK keeps the colour row");
}

#[test]
fn undo_and_redo_skip_the_cancelled_custom_matte() {
    use crate::shortcut_dispatch::tests::{app_harness, tap};
    use egui::{Key, Modifiers};

    let mut h = app_harness(app());
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none());
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"));

    tap(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(fields(&h, id).text("matte"), Some("none"));
    let picker_id = choose_matte(&mut h, "None", "Custom…").expect("Custom… can be picked after Undo");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    tap(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"));
    tap(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"), "there is no redo entry for the cancelled picker");

    let before = fields(&h, id);
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("Custom… can be picked again");
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    confirm(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    let accepted = fields(&h, id);
    assert_eq!(accepted.text("matte"), Some("custom"));
    assert_eq!(accepted.color("matteColor"), Some([0.0, 0.0, 1.0]));
    tap(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(fields(&h, id), before, "one Undo restores both the earlier choice and colour");
    tap(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(fields(&h, id), accepted, "one Redo reapplies both the choice and colour");
}

#[test]
fn cancel_right_after_opening_puts_back_the_opening_matte() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    let picker_id = choose_matte(&mut h, "None", "Custom…").expect("the picker opens");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("none"));
}

#[test]
fn ok_applies_the_picked_colour() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    let picker_id = choose_matte(&mut h, "None", "Custom…").expect("the picker opens");
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    confirm(h.state_mut(), picker_id).unwrap();
    h.run_steps(3);
    assert_eq!(fields(&h, id).text("matte"), Some("custom"));
    assert_eq!(fields(&h, id).color("matteColor"), Some([0.0, 0.0, 1.0]));
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let [r, g, b, a] = edge(&h);
    let want = [0.75, 0.0, 0.25];
    assert!([r, g, b].iter().zip(want).all(|(got, want)| (got - want).abs() <= 1.0 / 255.0) && a == 1.0, "{:?}", edge(&h));
}

#[test]
fn automation_sets_a_custom_matte_without_a_picker() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    set(&mut h, id, "matte", json!("custom"));
    set(&mut h, id, "matteColor", json!([0.0, 0.0, 1.0]));
    assert!(crate::color_picker_ui::top(h.state()).is_none(), "no picker opens for automation");
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let [r, g, b, _] = edge(&h);
    assert!((r - 0.75).abs() <= 1.0 / 255.0 && g.abs() <= 1.0 / 255.0 && (b - 0.25).abs() <= 1.0 / 255.0, "{:?}", edge(&h));
}

#[test]
fn picker_ok_preserves_a_matte_set_while_it_was_open() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    let picker_id = choose_matte(&mut h, "None", "Custom…").expect("the picker opens");
    set(&mut h, id, "matte", json!("gray"));
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    confirm(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"));
    assert_eq!(fields(&h, id).color("matteColor"), Some([0.0, 0.0, 1.0]));
}

#[test]
fn cancel_from_the_colour_row_keeps_the_custom_matte() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none());
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    picker::set_color(h.state_mut(), picker_id, "#0000ff");
    confirm(h.state_mut(), picker_id).unwrap();
    h.run_steps(3);
    // The Matte Color row's swatch asks for the same picker: its Cancel leaves the committed Custom… and colour alone.
    h.get_by_role_and_label(Role::ColorWell, "Matte Color").click();
    h.run_steps(4);
    let row_picker = crate::color_picker_ui::top(h.state()).expect("the row opens the picker");
    cancel(h.state_mut(), row_picker).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("custom"));
    assert_eq!(fields(&h, id).color("matteColor"), Some([0.0, 0.0, 1.0]));
}

#[test]
fn cancel_puts_back_a_remembered_matte() {
    let mut h = harness();
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none());
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(h.state_mut().session.undo(), "back to RGB");
    h.run_steps(2);
    // The dialog reopens on the remembered 50% Gray: a cancelled Custom… goes back to it.
    let id = open(h.state_mut(), "image.mode.indexedColor").unwrap();
    h.run_steps(3);
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("gray"));
}

#[test]
fn the_dialog_keeps_no_extra_values_for_a_cancel() {
    // The dialog's own Undo steps its values: what it keeps to put a Matte back stays out of them.
    let mut h = harness();
    let id = open_indexed(&mut h);
    assert!(choose_matte(&mut h, "None", "50% Gray").is_none());
    let picker_id = choose_matte(&mut h, "50% Gray", "Custom…").expect("the picker opens");
    cancel(h.state_mut(), picker_id).unwrap();
    h.run_steps(4);
    let keys: Vec<String> = fields(&h, id).iter().map(|(key, _)| key.to_owned()).filter(|key| key.starts_with("matte")).collect();
    assert!(keys.iter().all(|key| key == "matte" || key == "matteColor"), "{keys:?}");
}

#[test]
fn a_new_opening_keeps_nothing_from_an_earlier_one() {
    let mut h = harness();
    // An OK with a custom matte: the dialog reopens on Custom… from now on.
    let id = open_indexed(&mut h);
    set(&mut h, id, "matte", json!("custom"));
    set(&mut h, id, "matteColor", json!([0.0, 0.0, 1.0]));
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(h.state_mut().session.undo());
    h.run_steps(2);
    // An opening that closes while the picker Custom… opened is up, after 50% Gray.
    let id = open(h.state_mut(), "image.mode.indexedColor").unwrap();
    h.run_steps(3);
    assert!(choose_matte(&mut h, "Custom…", "50% Gray").is_none());
    assert!(choose_matte(&mut h, "50% Gray", "Custom…").is_some());
    cancel(h.state_mut(), id).unwrap();
    h.run_steps(4);
    // The next opening shows Custom…: a Cancel of its colour row's picker puts back nothing from before.
    let id = open(h.state_mut(), "image.mode.indexedColor").unwrap();
    h.run_steps(3);
    assert_eq!(fields(&h, id).text("matte"), Some("custom"));
    h.get_by_role_and_label(Role::ColorWell, "Matte Color").click();
    h.run_steps(4);
    let row_picker = crate::color_picker_ui::top(h.state()).expect("the row opens the picker");
    cancel(h.state_mut(), row_picker).unwrap();
    h.run_steps(4);
    assert_eq!(fields(&h, id).text("matte"), Some("custom"), "nothing from the earlier opening comes back");
}
