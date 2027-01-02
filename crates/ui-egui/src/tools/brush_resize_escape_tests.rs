//! #17615: Escape during Alt+right-drag / Ctrl+Alt+drag keeps the size and hardness reached so far;
//! a lost pointer still restores the start values. Nothing is painted and no History state is added.

use craft::behavior::PointerButton;
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Key, Modifiers};
use serde_json::json;

use super::*;
use crate::canvas::testing;

fn ctrl_alt() -> Modifiers {
    Modifiers { alt: true, ctrl: true, ..Default::default() }
}

fn alt() -> Modifiers {
    Modifiers { alt: true, ..Default::default() }
}

fn mods_of(m: Modifiers) -> Mods {
    Mods { cmd: false, ctrl: m.ctrl, alt: m.alt, shift: m.shift }
}

/// A 200 x 100 white document with the Brush at 100 % zoom, hardness 0 %, size 13 px.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 0.0, "opacity": 1.0}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    testing::on_a_mac(&app);
    app
}

fn settle(app: &mut PhotocraftApp, host: &WindowHost) {
    for _ in 0..64 {
        testing::frame(app);
        if host.injected_idle() {
            return;
        }
    }
    panic!("the injected input was not taken");
}

/// Starts a resize drag of `button` with `held` at document 100,50 and moves 20 screen points right, then 100 down.
fn drag(app: &mut PhotocraftApp, button: PointerButton, held: Modifiers) {
    testing::shown(app);
    let host = WindowHost::of(&testing::ctx(app));
    let start = testing::to_screen(app, [100.0, 50.0]);
    host.inject_click(egui::ViewportId::ROOT, start, button, 1, mods_of(held), true);
    settle(app, &host);
    for down in [0.0, 50.0, 100.0] {
        host.inject_move(egui::ViewportId::ROOT, start + egui::vec2(20.0, down), mods_of(held), 0.0);
        settle(app, &host);
    }
}

fn hardness(app: &PhotocraftApp) -> i32 {
    (app.session.tools.brush.hardness * 100.0).round() as i32
}

fn size(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.size
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn escape_keeps_the_size_and_hardness_the_drag_reached() {
    let mut a = app();
    let before = steps(&a);
    for (button, held) in [(PointerButton::Secondary, alt()), (PointerButton::Primary, ctrl_alt())] {
        a.run("tools.setBrush", json!({"brush": {"size": 13.5, "hardness": 0.0}})).unwrap();
        drag(&mut a, button, held);
        assert_eq!(hardness(&a), 25, "{button:?}: 100 points down from 0 %");
        let reached = size(&a);
        assert!(reached > 13.5 && reached.fract() != 0.0, "{button:?}: 20 points right, {reached}");
        assert!(a.brush_resize.active(), "{button:?}: the resize still runs");
        // The chord stays down: letting go of it would end the resize before Escape does (#17616).
        testing::key(&mut a, Key::Escape, held);
        assert!(!a.brush_resize.active(), "{button:?}: Escape ends the resize");
        assert_eq!((size(&a), hardness(&a)), (reached, 25), "{button:?}: Escape keeps the values");
        // Further movement before the button comes up changes nothing.
        let host = WindowHost::of(&testing::ctx(&a));
        let end = testing::to_screen(&a, [100.0, 50.0]) + egui::vec2(0.0, 200.0);
        host.inject_move(egui::ViewportId::ROOT, end, mods_of(held), 0.0);
        settle(&mut a, &host);
        host.inject_release(egui::ViewportId::ROOT, Some(end), Released::Button(button));
        settle(&mut a, &host);
        assert_eq!((size(&a), hardness(&a)), (reached, 25), "{button:?}: movement after Escape is ignored");
        assert_eq!(steps(&a), before, "{button:?}: no History state");
        assert!(a.ui.brush_picker.is_none(), "{button:?}: the release opens no brush picker");
    }
}

/// The window losing focus during the drag lets go of every key in the same pass the host cancels the press: the
/// cancel as a lost pointer wins, and the start values come back.
#[test]
fn losing_focus_during_the_drag_restores_the_start_values() {
    let mut a = app();
    drag(&mut a, PointerButton::Primary, ctrl_alt());
    assert_eq!(hardness(&a), 25);
    testing::lose_focus(&mut a);
    assert!(!a.brush_resize.active(), "losing focus ends the resize");
    assert_eq!((size(&a), hardness(&a)), (13.0, 0), "losing focus restores the start values");
}
