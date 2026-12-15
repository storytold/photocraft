//! #19642: the New Layer dialog's Opacity slider opens as a plain strip below the field's arrow, shifted so that its
//! knob sits under the arrow at the value the field holds, as measured in the reference application: at 0 % the strip
//! runs right of the arrow, at 100 % left of it, at 25 % a quarter of the track lies left of it. Near a screen edge
//! the strip stays on screen; while it is open it stays where it opened.

use egui::accesskit::Role;
use egui::{Key, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it in a window of `size`, its Opacity field at `value` %.
fn dialog(size: egui::Vec2, value: f64) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .with_context(ctx.clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = super::testing::top(h.state());
    h.run_steps(4);
    super::testing::set(h.state_mut(), id, "opacity", json!(value)).unwrap();
    h.run_steps(2);
    h
}

fn arrow(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Button, "Slider").rect()
}

/// Clicks the arrow; the open slider's rect.
fn open(h: &mut H) -> Rect {
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    h.get_by_role(Role::Slider).rect()
}

/// The popup the slider is drawn in.
fn strip(h: &H, slider: Rect) -> Rect {
    h.ctx.layer_id_at(slider.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the slider's popup")
}

#[test]
fn the_knob_opens_under_the_arrow_at_the_fields_value() {
    // Where the arrow's centre lies along the slider, as a share of its width: the knob's centre sits within half a
    // knob of the track's end at 0 and 100 %, and on the track's middle at 50 %.
    for (value, low, high) in [(0.0, 0.0, 0.12), (25.0, 0.15, 0.35), (50.0, 0.47, 0.53), (100.0, 0.88, 1.0)] {
        let mut h = dialog(egui::vec2(1280.0, 800.0), value);
        let button = arrow(&h);
        let slider = open(&mut h);
        let at = (button.center().x - slider.left()) / slider.width();
        assert!((low..=high).contains(&at), "at {value} % the arrow's centre is {at:.2} of the way along the slider {slider:?}, arrow {button:?}");
        let popup = strip(&h, slider);
        assert!(popup.top() >= button.bottom() - 0.5, "at {value} % the strip {popup:?} lies below the arrow {button:?}");
    }
}

#[test]
fn the_strip_is_a_low_band_around_the_slider_alone() {
    let mut h = dialog(egui::vec2(1280.0, 800.0), 25.0);
    let slider = open(&mut h);
    let popup = strip(&h, slider);
    assert!(popup.height() <= slider.height() + 8.0, "the strip {popup:?} is barely taller than its slider {slider:?}: no frame, ticks or label");
    assert!(popup.width() <= slider.width() + 8.0, "the strip {popup:?} is barely wider than its slider {slider:?}");
}

#[test]
fn the_strip_stays_where_it_opened_while_the_value_changes() {
    let mut h = dialog(egui::vec2(1280.0, 800.0), 25.0);
    let slider = open(&mut h);
    // Focus the slider with a press on the knob, under the arrow, which leaves the value where it is.
    let knob = arrow(&h).center().x;
    let at = egui::pos2(knob, slider.center().y);
    h.hover_at(at);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(2);
    h.key_press(Key::End);
    h.run_steps(4);
    let moved = h.get_by_role(Role::Slider).rect();
    assert!((moved.left() - slider.left()).abs() < 0.5, "End moves the knob, not the strip: {slider:?} to {moved:?}");
}

#[test]
fn near_the_screen_edge_the_strip_stays_on_screen() {
    // The dialog fills the narrow window, so at 0 % a strip that ran right of the arrow would leave the screen.
    let mut h = dialog(egui::vec2(560.0, 400.0), 0.0);
    let screen = h.ctx.content_rect();
    let button = arrow(&h);
    let slider = open(&mut h);
    let popup = strip(&h, slider);
    assert!(button.center().x + popup.width() * 0.9 > screen.right(), "the arrow {button:?} is near the edge of {screen:?}");
    assert!(screen.contains_rect(popup), "the strip {popup:?} stays inside the screen {screen:?}");
}
