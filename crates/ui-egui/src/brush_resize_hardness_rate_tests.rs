//! #17569: Alt+right-drag (or Ctrl+Alt+drag) changes the brush hardness by 0.25 % per screen point,
//! rounded to a whole percent: 400 points take it from 0 % to 100 %.

use craft::behavior::PointerButton;
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::Modifiers;
use serde_json::json;

use super::*;

use crate::canvas::testing;

fn ctrl_alt() -> Modifiers {
    Modifiers { alt: true, ctrl: true, ..Default::default() }
}

fn mods_of(m: Modifiers) -> Mods {
    Mods { cmd: false, ctrl: m.ctrl, alt: m.alt, shift: m.shift }
}

/// A 200 x 100 white document with the Pencil active at 100 % zoom and a 40 px brush of hardness 0 %, so a screen point is a
/// document point.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.0}})).unwrap();
    app.ui.tool = Tool::Pencil;
    app.sync_views();
    // The Ctrl+Alt chord is a Mac gesture: off macOS the window host reports Ctrl as the command key.
    testing::on_a_mac(&app);
    app
}

/// Runs frames until the window host has delivered the queued input.
fn settle(app: &mut PhotocraftApp, host: &WindowHost) {
    for _ in 0..64 {
        testing::frame(app);
        if host.injected_idle() {
            return;
        }
    }
    panic!("the injected input was not taken");
}

/// The resize drag with Ctrl+Alt and the primary button, from the canvas point at document 100,50,
/// moved `down` **screen points** in two steps and released.
fn drag_down(app: &mut PhotocraftApp, down: f32) {
    testing::shown(app);
    let host = WindowHost::of(&testing::ctx(app));
    let start = testing::to_screen(app, [100.0, 50.0]);
    let at = |k: f32| start + egui::vec2(0.0, down * k / 2.0);
    host.inject_click(egui::ViewportId::ROOT, start, PointerButton::Primary, 1, mods_of(ctrl_alt()), true);
    settle(app, &host);
    for k in 1..=2 {
        host.inject_move(egui::ViewportId::ROOT, at(k as f32), mods_of(ctrl_alt()), 0.0);
        settle(app, &host);
    }
    host.inject_release(egui::ViewportId::ROOT, Some(at(2.0)), Released::Button(PointerButton::Primary));
    settle(app, &host);
}

/// The brush's hardness as a whole percent.
fn hardness(app: &PhotocraftApp) -> i32 {
    (app.session.tools.brush.hardness * 100.0).round() as i32
}

/// 0.25 % per screen point, rounded to a whole percent.
#[test]
fn the_hardness_moves_a_quarter_percent_per_screen_point() {
    let mut a = app();
    drag_down(&mut a, 50.0);
    assert_eq!(hardness(&a), 13, "50 points down from 0 %");

    // 38 % - 50 x 0.25 % = 25.5 %, rounded half up.
    a.run("tools.setBrush", json!({"brush": {"hardness": 0.38}})).unwrap();
    drag_down(&mut a, -50.0);
    assert_eq!(hardness(&a), 26, "50 points up from 38 %");
}
