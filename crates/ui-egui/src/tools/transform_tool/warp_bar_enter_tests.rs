//! #27757: a pick in the Warp options bar (a style, a grid size, the orientation) left the key focus on the bar's
//! control, so Enter opened the list again and never applied the warp. Driven through the window with pointer and key
//! events.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{CUSTOM_GRID, warp_values};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole window over a document with a 200 × 150 pixel layer, Warp open on it.
fn warping() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 500, "height": 400})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 150, "y": 120, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
    h.run_steps(4);
    assert!(is_open(&h), "Warp is open");
    h
}

fn is_open(h: &H) -> bool {
    h.state().ui.transform.is_some()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

fn style(h: &H) -> String {
    warp_values(h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping")).style
}

/// The (columns, rows) of the warp being edited.
fn grid(h: &H) -> (usize, usize) {
    let w = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping");
    (w.mesh.us.len() - 1, w.mesh.vs.len() - 1)
}

/// Whether the bar's list `list` has the key focus.
fn focused(h: &H, list: &str) -> bool {
    h.get_by_role_and_label(Role::ComboBox, list).is_focused()
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

/// Opens the bar's list `list` and clicks its row `row`.
fn pick(h: &mut H, list: &str, row: &str) {
    let at = h.get_by_role_and_label(Role::ComboBox, list).rect().center();
    click(h, at);
    let at = h.query_all_by_label(row).rfind(|n| n.accesskit_node().role() != Role::ComboBox).unwrap_or_else(|| panic!("a {row} row")).rect().center();
    click(h, at);
}

/// One Enter after a pick with the pointer, whose click closed the list, ends the session.
fn enter_applies(h: &mut H) {
    assert!(is_open(h), "the pick leaves the warp open");
    press(h, Key::Enter);
    assert!(!is_open(h), "Enter applies the warp; focus: {:?}", h.ctx.memory(|m| m.focused()));
}

#[test]
fn enter_applies_after_picking_a_style_and_the_one_already_shown() {
    let mut h = warping();
    let before = steps(&h);
    pick(&mut h, "Warp", "Arc");
    assert_eq!(style(&h), "arc");
    assert!(!focused(&h, "Warp"), "the pick gives the keys back");
    pick(&mut h, "Warp", "Arc");
    enter_applies(&mut h);
    assert_eq!(steps(&h), before + 1, "one Warp step");
}

/// The Grid list's Custom… row opens a dialog first; Enter applies the warp after its OK as well.
#[test]
fn enter_closes_the_warp_after_a_grid_pick() {
    let mut h = warping();
    let before = steps(&h);
    pick(&mut h, "Grid", "4 x 4");
    assert_eq!(grid(&h), (4, 4), "the pick sets the grid");
    assert!(!focused(&h, "Grid"), "the pick gives the keys back");
    pick(&mut h, "Grid", "Custom…");
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(CUSTOM_GRID)).expect("the dialog").id;
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(6);
    assert_eq!(grid(&h), (3, 3), "OK sets the dialog's grid");
    enter_applies(&mut h);
    assert_eq!(steps(&h), before, "the unchanged mesh closes the session without a step");
}

/// Enter in the Bend field takes the value only; after a click on the orientation it applies the warp.
#[test]
fn enter_takes_a_typed_bend_and_applies_after_a_click_on_the_orientation() {
    let mut h = warping();
    pick(&mut h, "Warp", "Arc");
    let before = steps(&h);
    let at = h.get_by_role_and_label(Role::SpinButton, "Bend").rect().center();
    click(&mut h, at);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text("-20".into()));
    h.run_steps(2);
    press(&mut h, Key::Enter);
    let warp = |h: &H| h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("the warp stays open").warp.clone();
    assert_eq!(warp(&h).bend, -20.0);
    let at = h.get_by_label("Change warp orientation").rect().center();
    click(&mut h, at);
    assert!(warp(&h).vertical, "the click turns the warp");
    assert!(!h.get_by_label("Change warp orientation").is_focused(), "the click gives the keys back");
    enter_applies(&mut h);
    assert_eq!(steps(&h), before + 1);
}

/// Escape in a list and the arrows on the closed list leave a keyboard user where they are in the bar, and a press
/// outside the list and the bar keeps the key focus where it lands. A row picked with Enter gives the keys back.
#[test]
fn only_a_pick_takes_the_focus_from_the_bar() {
    let mut h = warping();
    let list = h.get_by_role_and_label(Role::ComboBox, "Warp").rect().center();
    click(&mut h, list);
    press(&mut h, Key::Escape);
    assert!(is_open(&h) && focused(&h, "Warp"), "Escape closes the list and stays on it");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    assert_eq!(style(&h), "arcLower", "the closed list steps on");
    assert!(focused(&h, "Warp"));

    click(&mut h, list);
    assert!(h.query_all_by_role(Role::ListBoxOption).next().is_some(), "the list is open");
    let hue = h.get_by_role_and_label(Role::Slider, "Hue").rect().center();
    click(&mut h, hue);
    assert!(h.get_by_role_and_label(Role::Slider, "Hue").is_focused(), "focus: {:?}", h.ctx.memory(|m| m.focused()));

    click(&mut h, list);
    press(&mut h, Key::ArrowDown);
    assert_eq!(style(&h), "arcUpper", "the arrow reaches the next style");
    press(&mut h, Key::Enter);
    assert!(is_open(&h), "the first Enter only closes the list");
    press(&mut h, Key::Enter);
    assert!(!is_open(&h), "the second applies the warp");
}
