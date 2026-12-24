use std::sync::Arc;

use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::Rect as DocRect;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::control::{ControlRequest, Reply, handle};
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut AppHarness, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
}

fn open_transform() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for (command, params) in [
        ("file.new", json!({"width": 400, "height": 300})),
        ("layer.new.layer", json!({})),
        ("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})),
        ("edit.fill", json!({"color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    let mut h = app_harness(app);
    invoke(&mut h, "view.screenMode.standard");
    invoke(&mut h, "edit.freeTransform");
    assert!(task_bar_shown(&h), "the fixture shows the transform task bar");
    h
}

fn shift_tab(h: &mut AppHarness) {
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(6);
}

fn dock_shown(h: &AppHarness) -> bool {
    h.query_all_by_label_contains("Create a new layer").next().is_some()
}

fn task_bar_shown(h: &AppHarness) -> bool {
    let mut bars = h.query_all_by_role_and_label(Role::Group, "Contextual Task Bar");
    bars.any(|bar| bar.query_by_role_and_label(Role::Button, "Flip Horizontal").is_some())
}

fn tool_controls_shown(h: &AppHarness) -> bool {
    h.query_all_by_label("Options").next().is_some() && h.query_all_by_label_contains("Move Tool").next().is_some()
}

#[test]
fn shift_tab_hides_and_restores_the_transform_task_bar_without_editing() {
    let mut h = open_transform();
    assert!(dock_shown(&h) && tool_controls_shown(&h));
    let document = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let session = h.state().ui.transform.as_ref().unwrap().id;
    let view = &h.state().ui.views[0];
    let (zoom, center) = (view.zoom, view.center);

    for shown in [false, true, false] {
        shift_tab(&mut h);
        assert_eq!(dock_shown(&h), shown);
        assert_eq!(task_bar_shown(&h), shown);
        assert_eq!(super::shown_rect(h.state(), &h.ctx).is_some(), shown);
        assert!(tool_controls_shown(&h));
        assert_eq!(h.state().ui.transform.as_ref().map(|transform| transform.id), Some(session));
        let view = &h.state().ui.views[0];
        assert_eq!((view.zoom, view.center), (zoom, center));
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    }

    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(h.state().ui.transform.is_none());
    assert!(!dock_shown(&h) && !task_bar_shown(&h));
    let active = h.state().session.active().unwrap();
    assert!(Arc::ptr_eq(&active.doc, &document));
    assert_eq!(active.history.past_len(), history);
}

/// Window > Contextual Task Bar is the Free Transform bar's one way to hide (it has no More menu, #16756).
#[test]
fn restoring_the_dock_respects_the_window_menu_hiding_the_task_bar() {
    let mut h = open_transform();
    invoke(&mut h, "window.panel.contextualTaskBar");
    assert!(!h.state().ui.panels.context_task_bar);
    shift_tab(&mut h);
    assert!(!dock_shown(&h) && !task_bar_shown(&h));
    shift_tab(&mut h);
    assert!(dock_shown(&h) && !task_bar_shown(&h));
    assert!(h.state().ui.transform.is_some());
}

fn crop_bar_shown(h: &AppHarness) -> bool {
    let mut bars = h.query_all_by_role_and_label(Role::Group, "Contextual Task Bar");
    bars.any(|bar| bar.query_by_role_and_label(Role::Button, "Straighten").is_some())
}

#[test]
fn shift_tab_hides_and_restores_the_crop_task_bar_with_the_dock() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut h = app_harness(app);
    invoke(&mut h, "view.screenMode.standard");
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.set", json!({"tool": "crop"}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.set: expected an immediate reply") };
    assert_eq!(reply["ok"], true, "ui.set tool crop: {reply}");
    h.state_mut().canvas_tools.crop.tool.crop_to(CropBox::new(DocRect::new(100.0, 100.0, 300.0, 200.0), 0.0));
    h.run_steps(4);
    assert!(dock_shown(&h) && crop_bar_shown(&h), "the fixture shows the dock and the crop task bar");

    for shown in [false, true] {
        shift_tab(&mut h);
        assert_eq!(dock_shown(&h), shown);
        assert_eq!(crop_bar_shown(&h), shown, "the crop task bar follows the dock");
        assert_eq!(crate::crop_task_bar::eligible(h.state()), shown);
        assert!(h.state().canvas_tools.crop.tool.frame().is_some(), "Shift+Tab keeps the crop frame");
    }
}

fn any_task_bar_shown(h: &AppHarness) -> bool {
    h.query_all_by_role_and_label(Role::Group, "Contextual Task Bar").next().is_some()
}

/// The image-layer bar is the canvas's fallback when no other bar draws, so it must hide with the dock too, or
/// Shift+Tab swaps the selection bar for it (#20125).
#[test]
fn shift_tab_hides_every_task_bar_over_a_selection_on_a_pixel_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 60})).unwrap();
    let mut h = app_harness(app);
    invoke(&mut h, "view.screenMode.standard");
    assert!(dock_shown(&h) && any_task_bar_shown(&h), "the fixture shows the dock and a task bar");

    for shown in [false, true] {
        shift_tab(&mut h);
        assert_eq!(dock_shown(&h), shown);
        assert_eq!(any_task_bar_shown(&h), shown, "no task bar takes the hidden one's place");
        assert_eq!(crate::tools::place_action_bar::eligible(h.state()), shown, "ui.inspect reports the image bar hidden with the dock");
    }
}
