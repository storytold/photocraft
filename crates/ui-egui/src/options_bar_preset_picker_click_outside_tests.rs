//! #19789: a click outside the open tool preset picker closes it, and the same press still reaches what is under the
//! pointer: the canvas paints, a toolbar button picks its tool, a right-click opens the canvas menu, a menu title opens
//! its menu.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Tool Preset Picker";

/// The app with a new document and `tool` chosen.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    crate::canvas::testing::not_a_mac(app.ctx());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    app_harness(app)
}

/// The options bar's tool icon: the highest node named after the tool (the toolbar's button for it is lower).
fn tool_icon(h: &H, tool: Tool) -> Rect {
    h.query_all_by_label(tool.label()).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the options bar's tool icon")
}

/// The picker's popover, while it is shown.
fn picker(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(PICKER)).map(|n| n.rect())
}

/// One press and release of `button` at `at`.
fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The app with `tool` chosen and the picker open; returns the popover too.
fn opened(tool: Tool) -> (H, Rect) {
    let mut h = harness(tool);
    let icon = tool_icon(&h, tool);
    click(&mut h, icon.center(), PointerButton::Primary);
    let popover = picker(&h).expect("a click on the tool icon opens the picker");
    assert!(h.state().ui.tool_preset_picker);
    (h, popover)
}

fn assert_closed(h: &H, what: &str) {
    assert!(!h.state().ui.tool_preset_picker, "{what} closes the picker");
    assert!(picker(h).is_none(), "{what} removes the picker's popover");
}

fn canvas_centre(h: &H) -> Pos2 {
    crate::canvas::testing::view(h.state()).expect("the canvas shows a view").rect.center()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_canvas_click_with_the_brush_closes_the_picker_and_paints() {
    let (mut h, popover) = opened(Tool::Brush);
    let at = canvas_centre(&h);
    assert!(!popover.contains(at), "the canvas point is outside the picker: {at:?} vs {popover:?}");
    let before = steps(&h);
    click(&mut h, at, PointerButton::Primary);
    assert_closed(&h, "a click on the canvas");
    assert!(steps(&h) > before, "the same click painted a dab: a history step was added");
}

#[test]
fn a_toolbar_click_closes_the_picker_and_selects_that_tool() {
    let (mut h, popover) = opened(Tool::Brush);
    let button = h
        .query_all_by_label(Tool::RectMarquee.label())
        .map(|n| n.rect())
        .find(|r| !popover.contains(r.center()))
        .expect("the toolbar's Rectangular Marquee button, outside the picker");
    click(&mut h, button.center(), PointerButton::Primary);
    assert_closed(&h, "a click on a toolbar button");
    assert_eq!(h.state().ui.tool, Tool::RectMarquee, "the same click chose the button's tool");
}

#[test]
fn a_right_click_on_the_canvas_closes_the_picker_and_opens_the_canvas_menu() {
    let (mut h, popover) = opened(Tool::RectMarquee);
    let at = canvas_centre(&h);
    assert!(!popover.contains(at), "the canvas point is outside the picker: {at:?} vs {popover:?}");
    assert!(h.state().ui.canvas_tool_menu.is_none());
    click(&mut h, at, PointerButton::Secondary);
    assert_closed(&h, "a right-click on the canvas");
    assert!(h.state().ui.canvas_tool_menu.is_some(), "the same right-click opened the canvas menu");
}

#[test]
fn a_click_on_the_edit_menu_title_closes_the_picker_and_opens_the_menu() {
    let (mut h, popover) = opened(Tool::Brush);
    let menus = h.query_all_by_role(Role::Menu).count();
    let title = h.query_all_by_label("Edit").map(|n| n.rect()).find(|r| !popover.contains(r.center())).expect("the menu bar's Edit title, outside the picker");
    click(&mut h, title.center(), PointerButton::Primary);
    assert_closed(&h, "a click on a menu title");
    assert!(h.query_all_by_role(Role::Menu).count() > menus, "the same click opened the Edit menu");
}
