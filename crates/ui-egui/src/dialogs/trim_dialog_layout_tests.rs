//! #26682: Image › Trim opens the reference application's Trim dialog: a "Based on" group of three radios, a "Trim
//! away" group with Top and Left over Bottom and Right, OK and Cancel at the top right, and letters that work without
//! Alt (a, o, m pick a radio; t, l, b, r toggle a side). The command, its params and the remembered values stay.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::new_doc_remember_tests::{AppHarness, app, harness};

const COMMAND: &str = "image.trim";
const RADIOS: [&str; 3] = ["Transparent pixels", "Top left pixel color", "Bottom right pixel color"];

/// The dialog over a 48x32 transparent document with a 30x20 black block at (5, 5): every side has something to trim.
fn dialog() -> (AppHarness, DialogId) {
    let mut a = app();
    a.run("file.new", json!({"width": 48, "height": 32, "background": "transparent"})).unwrap();
    a.run("select.rect", json!({"x": 5, "y": 5, "width": 30, "height": 20})).unwrap();
    a.run("edit.fill", json!({"color": "#000000"})).unwrap();
    a.run("select.deselect", json!({})).unwrap();
    let mut h = harness(a);
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    (h, id)
}

fn based_on(h: &AppHarness, id: DialogId) -> String {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the Trim dialog");
    dialog.fields().text("basedOn").expect("a Based on value").to_owned()
}

/// The sides' boxes as top, left, bottom, right.
fn sides(h: &AppHarness, id: DialogId) -> [bool; 4] {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the Trim dialog");
    ["top", "left", "bottom", "right"].map(|key| dialog.fields().bool(key).expect("a side"))
}

fn rect(h: &AppHarness, role: Role, label: &str) -> Rect {
    h.get_by_role_and_label(role, label).rect()
}

/// A letter key without a modifier, as a keyboard sends it: the press and the letter it types in one frame.
fn press(h: &mut AppHarness, key: Key, typed: &str) {
    h.input_mut()
        .events
        .extend([Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text(typed.into())]);
    h.run_steps(2);
    h.input_mut().events.push(Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// Whether the live region says `text`: it joins announcements with ". " and may mark a repeat with a trailing
/// zero-width space.
fn said(h: &AppHarness, text: &str) -> bool {
    h.query_all_by_role(Role::Status).filter_map(|n| n.accesskit_node().label()).any(|label| {
        let label = label.strip_suffix('\u{200b}').unwrap_or(&label);
        label.split(". ").any(|message| message == text)
    })
}

fn open_dialogs(h: &AppHarness, id: DialogId) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

#[test]
fn based_on_is_three_radios_in_the_reference_order() {
    let (mut h, id) = dialog();
    let tops = RADIOS.map(|label| rect(&h, Role::RadioButton, label).top());
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "Transparent pixels, Top left, Bottom right, top to bottom: {tops:?}");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Based On").is_none(), "no drop-down is left");
    for (label, value) in [(RADIOS[2], "bottomRight"), (RADIOS[1], "topLeft"), (RADIOS[0], "transparent")] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_steps(2);
        assert_eq!(based_on(&h, id), value, "{label}");
    }
}

#[test]
fn trim_away_is_top_and_left_over_bottom_and_right_all_on() {
    let (h, id) = dialog();
    assert_eq!(sides(&h, id), [true; 4], "all four sides open ticked");
    let [top, left, bottom, right] = ["Top", "Left", "Bottom", "Right"].map(|label| rect(&h, Role::CheckBox, label));
    assert!(left.left() >= top.right(), "Left stands after Top: {top:?} {left:?}");
    assert!(right.left() >= bottom.right(), "Right stands after Bottom: {bottom:?} {right:?}");
    assert!(top.y_range().intersects(left.y_range()), "Top and Left share a row: {top:?} {left:?}");
    assert!(bottom.y_range().intersects(right.y_range()), "Bottom and Right share a row: {bottom:?} {right:?}");
    assert!(bottom.top() >= top.bottom() && right.top() >= left.bottom(), "the second row is under the first");
    let radios = rect(&h, Role::RadioButton, RADIOS[2]);
    assert!(top.top() >= radios.bottom(), "Trim away is under Based on");
}

#[test]
fn ok_and_cancel_stand_at_the_top_right_and_enter_trims() {
    let (mut h, id) = dialog();
    let (ok, cancel) = (rect(&h, Role::Button, "OK"), rect(&h, Role::Button, "Cancel"));
    let first = rect(&h, Role::RadioButton, RADIOS[0]);
    let last = rect(&h, Role::CheckBox, "Right");
    for label in RADIOS {
        assert!(ok.left() >= rect(&h, Role::RadioButton, label).right(), "OK is right of {label}");
    }
    assert!(ok.left() >= last.right(), "OK is right of the sides");
    assert!(cancel.top() >= ok.bottom(), "Cancel is under OK");
    assert!(cancel.bottom() <= last.top() && ok.top() <= first.bottom(), "the buttons stand at the top, not at the foot: {ok:?} {cancel:?} {last:?}");

    let steps = h.state().session.active().unwrap().history.past_len();
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!open_dialogs(&h, id), "Enter is OK");
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "Enter trimmed");
    assert_eq!((st.doc.size.width, st.doc.size.height), (30, 20), "the transparent border is gone on all four sides");
}

#[test]
fn the_letters_pick_radios_and_toggle_sides_without_alt() {
    let (mut h, id) = dialog();
    assert_eq!(based_on(&h, id), "transparent");
    for (key, typed, value) in [(Key::M, "m", "bottomRight"), (Key::O, "o", "topLeft"), (Key::A, "a", "transparent")] {
        press(&mut h, key, typed);
        assert_eq!(based_on(&h, id), value, "{typed}");
    }
    assert!(said(&h, RADIOS[0]), "the picked radio is announced: the focus did not move to it");
    let mut expected = [true; 4];
    for (at, (key, typed)) in [(Key::T, "t"), (Key::L, "l"), (Key::B, "b"), (Key::R, "r")].into_iter().enumerate() {
        press(&mut h, key, typed);
        expected[at] = false;
        assert_eq!(sides(&h, id), expected, "{typed} unticks its side only");
    }
    assert!(said(&h, "Right off"), "the unticked side is announced");
    press(&mut h, Key::L, "l");
    assert_eq!(sides(&h, id), [false, true, false, false], "a second l ticks Left again");
    assert!(said(&h, "Left on"), "the ticked side is announced");
    assert_eq!(based_on(&h, id), "transparent", "the sides' letters leave the radios alone");
    assert!(open_dialogs(&h, id), "the letters leave the dialog open");
}

#[test]
fn the_letter_of_a_greyed_radio_picks_nothing() {
    let mut a = app();
    a.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let mut h = harness(a);
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(based_on(&h, id), "topLeft", "a visible Background greys Transparent pixels");
    press(&mut h, Key::A, "a");
    assert_eq!(based_on(&h, id), "topLeft", "a does not pick the greyed radio");
    press(&mut h, Key::M, "m");
    assert_eq!(based_on(&h, id), "bottomRight", "the other letters still work");
}

/// The letters' choices reach the command as its params and are what the dialog opens with next time.
#[test]
fn the_letters_choices_run_the_command_and_are_remembered() {
    let (mut h, id) = dialog();
    press(&mut h, Key::M, "m");
    press(&mut h, Key::L, "l");
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    let params = crate::filter_dialog::command_params(COMMAND, dialog.fields());
    assert_eq!(params, json!({"basedOn": "bottomRight", "top": true, "bottom": true, "left": false, "right": true}));
    h.key_press(Key::Enter);
    h.run_steps(4);
    let size = h.state().session.active().unwrap().doc.size;
    // The block ends at x 35 and the left side is kept; top and bottom close in on its 20 rows.
    assert_eq!((size.width, size.height), (35, 20), "everything but the left border is trimmed");

    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(based_on(&h, id), "bottomRight", "the radio is remembered");
    assert_eq!(sides(&h, id), [true, false, true, true], "the sides are remembered");
}

/// Alt with a letter does what the letter alone does, where Alt types no character.
#[test]
fn alt_with_a_letter_works_as_the_letter_alone() {
    let (mut h, id) = dialog();
    craft::ui::testing::windows::set_os(&h.ctx, craft::host::target::Os::Windows);
    h.run_steps(2);
    for (key, typed, announced) in [(Key::M, "m", RADIOS[2]), (Key::L, "l", "Left off")] {
        h.input_mut().events.extend([
            Event::ModifiersChanged(Modifiers::ALT),
            Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Text(typed.into()),
        ]);
        h.run_steps(2);
        h.input_mut().events.extend([
            Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::ALT },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        h.run_steps(3);
        assert!(said(&h, announced), "Alt+{typed} announces {announced}");
    }
    assert_eq!(based_on(&h, id), "bottomRight", "Alt+M picks Bottom right pixel color");
    assert_eq!(sides(&h, id), [true, false, true, true], "Alt+L unticks Left");
}

/// A side set from outside the dialog takes a boolean only.
#[test]
fn a_side_set_from_outside_takes_a_boolean_only() {
    let (mut h, id) = dialog();
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "left", json!("no")).is_err());
    assert_eq!(sides(&h, id), [true; 4]);
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "left", json!(false)).is_ok());
    h.run_steps(2);
    assert_eq!(sides(&h, id), [true, false, true, true]);
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "__sides", json!(true)).is_err(), "the grid row's key is no side");
}

/// A held letter auto-repeats; the side toggles for the press, not for each repeat.
#[test]
fn a_held_side_letter_toggles_once() {
    let (mut h, id) = dialog();
    let key = Key::T;
    let down = |repeat| Event::Key { key, physical_key: Some(key), pressed: true, repeat, modifiers: Modifiers::NONE };
    h.input_mut().events.extend([down(false), down(true), down(true)]);
    h.run_steps(1);
    assert_eq!(sides(&h, id), [false, true, true, true], "the press and two repeats in one frame untick Top once");
    for _ in 0..3 {
        h.input_mut().events.push(down(true));
        h.run_steps(1);
        assert_eq!(sides(&h, id), [false, true, true, true], "a repeat in a later frame leaves Top as it is");
    }
    h.input_mut().events.push(Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    press(&mut h, key, "t");
    assert_eq!(sides(&h, id), [true; 4], "a new press ticks Top again");
}

/// Two presses of a side's letter that arrive in one frame are two toggles.
#[test]
fn two_presses_of_a_side_letter_in_one_frame_toggle_twice() {
    let (mut h, id) = dialog();
    let key = Key::T;
    let event = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
    h.input_mut().events.extend([event(true), event(false), event(true), event(false)]);
    h.run_steps(2);
    assert_eq!(sides(&h, id), [true; 4], "Top is unticked and ticked again");
}

/// A held radio letter auto-repeats; a repeat does not take back a radio clicked while the key is down.
#[test]
fn a_held_radio_letter_leaves_a_clicked_radio_picked() {
    let (mut h, id) = dialog();
    let key = Key::M;
    let down = |repeat| Event::Key { key, physical_key: Some(key), pressed: true, repeat, modifiers: Modifiers::NONE };
    h.input_mut().events.push(down(false));
    h.run_steps(1);
    assert_eq!(based_on(&h, id), "bottomRight");
    h.get_by_role_and_label(Role::RadioButton, RADIOS[1]).click();
    h.run_steps(2);
    assert_eq!(based_on(&h, id), "topLeft", "the click picks Top left pixel color");
    h.input_mut().events.push(down(true));
    h.run_steps(2);
    assert_eq!(based_on(&h, id), "topLeft", "the repeat of the held m leaves the clicked radio picked");
}
