//! #30941: Escape with the right-click menu of the Content-Aware Scale box open closes only the menu, as in Free
//! Transform; the next Escape cancels the session.

use craft::behavior::kurbo::Point;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::{menu_row, right_click};
use crate::shortcut_dispatch::tests::tap;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a painted layer; its Layers row is clicked first, so it has the keyboard, with `from_layers`.
fn session(command: &str, from_layers: bool) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 8, "y": 8, "width": 48, "height": 32})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(6);
    if from_layers {
        let row = crate::layers_panel_nodes::row(&h, "Paint").center();
        crate::layers_panel_nodes::click(&mut h, row, Modifiers::NONE);
    }
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(6);
    h
}

fn open_menu(h: &mut H) {
    let at = to_screen(h.state(), [30.0, 24.0]);
    right_click(h, at, Modifiers::NONE);
    h.run_steps(4);
    assert!(menu_row(h, "Skew").is_some(), "the box's menu opened");
}

/// Escape with the menu open leaves the box as it is and closes the menu; the next one cancels the session.
fn escape_closes_the_menu_first(command: &str, from_layers: bool) {
    let mut h = session(command, from_layers);
    let case = format!("{command}, from the Layers panel: {from_layers}");
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        b.quad = [Point::new(8.0, 8.0), Point::new(40.0, 8.0), Point::new(40.0, 40.0), Point::new(8.0, 40.0)];
    });
    if let Some(options) = h.state_mut().ui.transform.as_mut().unwrap().content_aware.as_mut() {
        options.amount = 60.0;
    }
    h.run_steps(4);
    let shown = |h: &H| h.state().ui.transform.as_ref().map(|t| (t.session.quad(), t.content_aware.clone()));
    let before = shown(&h);
    let steps = h.state().session.active().unwrap().history.past_len();
    open_menu(&mut h);

    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(menu_row(&h, "Skew").is_none(), "{case}: Escape closes the menu");
    assert_eq!(shown(&h), before, "{case}: the box and its options stay");
    assert!(h.state().transform_preview.is_some(), "{case}: so does the preview");

    // A second menu works as the first did.
    open_menu(&mut h);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(shown(&h), before, "{case}: the box stays again");

    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().ui.transform.is_none(), "{case}: the next Escape cancels the session");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "{case}: nothing was applied");
}

#[test]
fn escape_closes_the_content_aware_scale_menu_and_keeps_the_box() {
    escape_closes_the_menu_first("edit.contentAwareScale", false);
}

#[test]
fn a_box_opened_from_the_layers_panel_answers_escape_too() {
    escape_closes_the_menu_first("edit.contentAwareScale", true);
}

#[test]
fn free_transform_keeps_closing_its_menu_first() {
    for from_layers in [false, true] {
        escape_closes_the_menu_first("edit.freeTransform", from_layers);
    }
}

#[test]
fn escape_without_a_menu_cancels_at_once() {
    let mut h = session("edit.contentAwareScale", false);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().ui.transform.is_none());
}

/// The box with the History flyout open and the keyboard on the canvas, after a drag of the box's corner.
fn with_flyout(command: &str) -> H {
    let mut h = session(command, false);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.history", json!({})).unwrap();
    h.run_steps(6);
    let (from, to) = (to_screen(h.state(), [56.0, 40.0]), to_screen(h.state(), [50.0, 36.0]));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for event in [egui::Event::PointerMoved(from), button(from, true), egui::Event::PointerMoved(to), button(to, false)] {
        h.event(event);
    }
    h.run_steps(4);
    assert!(flyout_open(&h) && h.state().ui.transform.is_some());
    h
}

fn flyout_open(h: &H) -> bool {
    h.state().ui.flyout.as_deref() == Some("history")
}

#[test]
fn escape_closes_the_menu_and_leaves_an_open_panel_flyout() {
    let mut h = with_flyout("edit.contentAwareScale");
    open_menu(&mut h);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(menu_row(&h, "Skew").is_none(), "Escape closes the menu");
    assert!(h.state().ui.transform.is_some() && flyout_open(&h), "and nothing else");
}

/// Without a menu the flyout has the first Escape and the box the next one, in both sessions.
#[test]
fn an_open_panel_flyout_closes_before_the_session_as_in_free_transform() {
    for command in ["edit.freeTransform", "edit.contentAwareScale"] {
        let mut h = with_flyout(command);
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert!(!flyout_open(&h) && h.state().ui.transform.is_some(), "{command}: the first Escape closes the flyout");
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert!(h.state().ui.transform.is_none(), "{command}: the next one cancels");
    }
}
