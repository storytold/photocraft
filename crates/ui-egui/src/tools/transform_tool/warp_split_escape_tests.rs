//! #27832: Escape with a Split button of the Warp bar armed ends only the split mode; the warp and its edits stay, and
//! the next Escape cancels the warp. Driven through the window with pointer and key events.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole window over a document with a 200 × 150 pixel layer, Warp open on it with an Arc as its edit.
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
    let bounds = warp(&h).expect("Warp is open").bounds;
    warp::set_warp(h.state_mut(), Warp::preset(WarpStyle::Arc, 40.0, bounds));
    h.run_steps(4);
    h
}

fn warp(h: &H) -> Option<Warp> {
    h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone())
}

fn armed(h: &H) -> Option<WarpSplit> {
    h.state().transform_preview.as_ref().and_then(|pv| pv.split)
}

fn click(h: &mut H, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn press_escape(h: &mut H) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

fn escape_ends_the_split_then_the_warp(h: &mut H) {
    assert_eq!(armed(h), Some(WarpSplit::Vertical), "the split is armed");
    let before = warp(h);
    press_escape(h);
    assert_eq!(armed(h), None, "the first Escape ends the split mode");
    assert_eq!(warp(h), before, "and keeps the warp with its edit");
    assert!(before.is_some());
    press_escape(h);
    assert!(h.state().ui.transform.is_none(), "the second Escape cancels the warp");
}

#[test]
fn escape_after_a_click_on_split_ends_only_the_split() {
    let mut h = warping();
    click(&mut h, "Split Warp Vertically");
    escape_ends_the_split_then_the_warp(&mut h);
}

/// The canvas holds the key focus from the start of the warp, so its own Escape runs.
#[test]
fn escape_on_the_canvas_ends_only_the_split() {
    let mut h = warping();
    h.state_mut().transform_preview.as_mut().unwrap().split = Some(WarpSplit::Vertical);
    h.run_steps(2);
    escape_ends_the_split_then_the_warp(&mut h);
}

#[test]
fn the_cancel_button_cancels_the_warp_with_a_split_armed() {
    let mut h = warping();
    click(&mut h, "Split Warp Vertically");
    assert!(armed(&h).is_some());
    click(&mut h, "Cancel warp");
    assert!(h.state().ui.transform.is_none(), "the button cancels at once");
}

/// A cylinder has no grid to split, so a split armed before it was picked does not hold Escape back.
#[test]
fn escape_cancels_a_cylinder_at_once() {
    let mut h = warping();
    click(&mut h, "Split Warp Vertically");
    let b = warp(&h).unwrap().bounds;
    let cylinder = Warp::cylinder(&craft::imaging::ui::warp::CylinderValues::for_box(b).to_array(), b).unwrap();
    warp::set_warp(h.state_mut(), cylinder);
    h.run_steps(4);
    press_escape(&mut h);
    assert!(h.state().ui.transform.is_none());
}

/// #29240: a bar button that holds the key focus has no use for Escape, so the session gets it.
#[test]
fn escape_on_a_focused_bar_button_ends_the_split_then_the_warp() {
    let mut h = warping();
    h.get_by_label("Split Warp Vertically").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert!(h.get_by_label("Split Warp Vertically").is_focused(), "a key press leaves the focus on the button");
    escape_ends_the_split_then_the_warp(&mut h);
}

#[test]
fn escape_on_a_focused_bar_button_cancels_a_warp_with_no_split() {
    let mut h = warping();
    h.get_by_label("Split Warp Vertically").focus();
    h.run_steps(2);
    press_escape(&mut h);
    assert!(h.state().ui.transform.is_none());
}

/// An open list or popup of the bar, and a field being typed in, take the first Escape.
#[test]
fn escape_closes_an_open_list_or_popup_and_leaves_a_field_first() {
    for (role, label) in [(Role::ComboBox, "Warp"), (Role::Button, "Set warp guide line display options")] {
        let mut h = warping();
        let popups = |h: &H| craft::ui::runtime::overlay::open_popups(&h.ctx).len();
        h.get_by_role_and_label(role, label).focus();
        h.run_steps(2);
        h.key_press(Key::Space);
        h.run_steps(6);
        assert_eq!(popups(&h), 1, "Space opens {label}");
        press_escape(&mut h);
        h.run_steps(10);
        assert_eq!(popups(&h), 0, "Escape closes {label}");
        assert!(warp(&h).is_some(), "and keeps the warp");
        press_escape(&mut h);
        assert!(h.state().ui.transform.is_none(), "the next Escape cancels the warp from {label}");
    }

    let mut h = warping();
    h.get_by_role_and_label(Role::SpinButton, "Bend").focus();
    h.run_steps(2);
    h.event(Event::Text("7".into()));
    h.run_steps(2);
    press_escape(&mut h);
    assert!(warp(&h).is_some(), "Escape in a field is the field's");
}
