//! #17614: the Brush's Alt+right-drag (Ctrl+Alt+drag) judges each pointer movement on its own, as the reference
//! application does. A movement at least twice as wide as tall changes only the diameter, one more than three times as
//! tall as wide only the hardness, anything in between nothing. The hardness adds up per movement and is clamped at 0
//! and 100 % on the way, so travel past a limit is lost.

use craft::behavior::PointerButton;
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use serde_json::json;

use super::*;

use crate::canvas::testing;

/// A 200 x 100 white document with the Brush active, a 13 px brush of `hardness` and full opacity.
fn brush(hardness: f32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": hardness, "opacity": 1.0}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    // The Ctrl+Alt chord is a Mac gesture: off macOS the window host reports Ctrl as the command key.
    testing::on_a_mac(&app);
    app
}

fn chord() -> Mods {
    Mods { cmd: false, ctrl: true, alt: true, shift: false }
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

/// A resize drag in screen points: each [`step`](Self::step) is one pointer movement event.
struct Drag {
    host: WindowHost,
    at: egui::Pos2,
}

impl Drag {
    /// Presses the chord over the document point 100,50.
    fn press(app: &mut PhotocraftApp) -> Self {
        testing::shown(app);
        let host = WindowHost::of(&testing::ctx(app));
        let at = testing::to_screen(app, [100.0, 50.0]);
        host.inject_click(egui::ViewportId::ROOT, at, PointerButton::Primary, 1, chord(), true);
        settle(app, &host);
        Drag { host, at }
    }

    /// One movement of `dx`, `dy` screen points.
    fn step(&mut self, app: &mut PhotocraftApp, dx: f32, dy: f32) {
        self.at += egui::vec2(dx, dy);
        self.host.inject_move(egui::ViewportId::ROOT, self.at, chord(), 0.0);
        settle(app, &self.host);
    }

    /// `n` movements of `dx`, `dy` each.
    fn steps(&mut self, app: &mut PhotocraftApp, n: usize, dx: f32, dy: f32) {
        for _ in 0..n {
            self.step(app, dx, dy);
        }
    }

    fn release(self, app: &mut PhotocraftApp) {
        self.host.inject_release(egui::ViewportId::ROOT, Some(self.at), Released::Button(PointerButton::Primary));
        settle(app, &self.host);
    }
}

fn size(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.size
}

/// The brush's hardness as a whole percent.
fn hardness(app: &PhotocraftApp) -> i32 {
    (app.session.tools.brush.hardness * 100.0).round() as i32
}

/// The view's zoom: the diameter moves 2 document pixels per screen point over it.
fn zoom(app: &PhotocraftApp) -> f32 {
    testing::view(app).expect("the canvas shows the document").zoom as f32
}

/// (10,10) movements change nothing and (10,4) ones only the diameter, where measuring from the press would have changed
/// both. The Pencil still measures both values from the press.
#[test]
fn diagonal_movements_change_nothing_with_the_brush_and_both_values_with_the_pencil() {
    let mut a = brush(0.0);
    let mut drag = Drag::press(&mut a);
    drag.steps(&mut a, 4, 10.0, 10.0);
    assert_eq!((size(&a), hardness(&a)), (13.0, 0), "four (10,10) movements");
    drag.steps(&mut a, 4, 10.0, 4.0);
    let grown = 13.0 + 80.0 / zoom(&a);
    assert!((size(&a) - grown).abs() <= 1.0, "four (10,4) movements: diameter {} for {grown}", size(&a));
    assert_eq!(hardness(&a), 0, "four (10,4) movements leave the hardness");
    drag.release(&mut a);
    assert_eq!(hardness(&a), 0, "the release keeps it");

    a.ui.tool = Tool::Pencil;
    a.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 0.0}})).unwrap();
    let mut drag = Drag::press(&mut a);
    drag.steps(&mut a, 4, 10.0, 10.0);
    assert!(size(&a) > 13.0, "the diagonal grew the Pencil's brush");
    assert!(hardness(&a) > 0, "and raised its hardness");
    drag.release(&mut a);
}

/// Without touching a limit a drag back to the press point returns to the start value.
#[test]
fn a_drag_back_without_touching_a_limit_returns_to_the_start() {
    let mut a = brush(0.0);
    let mut drag = Drag::press(&mut a);
    drag.steps(&mut a, 2, 0.0, 50.0);
    assert_eq!(hardness(&a), 25, "100 points down from 0 %");
    drag.steps(&mut a, 2, 0.0, -50.0);
    assert_eq!(hardness(&a), 0, "and back");
    drag.release(&mut a);
}
