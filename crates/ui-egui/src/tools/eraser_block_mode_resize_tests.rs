//! #17696: the Eraser's Block mode takes no Alt+right-drag or Ctrl+Alt resize: no size/hardness HUD,
//! no value change, no erase and no history state. Pencil mode keeps today's resize.

use craft::behavior::PointerButton;
use craft::keymap::Mods;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::Modifiers;
use serde_json::json;

use super::*;

use crate::canvas::testing;
use crate::state::Tool;

fn ctrl_alt() -> Modifiers {
    Modifiers { alt: true, ctrl: true, ..Default::default() }
}

fn alt() -> Modifiers {
    Modifiers { alt: true, ..Default::default() }
}

fn mods_of(m: Modifiers) -> Mods {
    Mods { cmd: false, ctrl: m.ctrl, alt: m.alt, shift: m.shift }
}

/// A 64 × 64 red layer, the Eraser in `mode`, and a 40 px soft brush so a resize would show.
fn eraser(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.eraser_mode = mode.into();
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.2}})).unwrap();
    app.sync_views();
    testing::on_a_mac(&app);
    app
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn erased_since(app: &PhotocraftApp, journal: usize) -> bool {
    app.session.journal[journal..].iter().any(|(id, p)| (id == "paint.stroke" || id == "paint.pencil") && p["erase"] == json!(true))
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

type Drag = fn(&mut PhotocraftApp, [f64; 2], [f64; 2]);

/// Alt+right-drag from `from` to `to`.
fn alt_right_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    testing::shown(app);
    let host = WindowHost::of(&testing::ctx(app));
    let m = mods_of(alt());
    let pos = testing::to_screen(app, from);
    host.inject_click(egui::ViewportId::ROOT, pos, PointerButton::Secondary, 1, m, true);
    settle(app, &host);
    let step = |k: f64| [from[0] + (to[0] - from[0]) * k / 2.0, from[1] + (to[1] - from[1]) * k / 2.0];
    for k in 1..=2 {
        let pos = testing::to_screen(app, step(f64::from(k)));
        host.inject_move(egui::ViewportId::ROOT, pos, m, 0.0);
        settle(app, &host);
    }
    let pos = testing::to_screen(app, to);
    host.inject_move(egui::ViewportId::ROOT, pos, m, 0.0);
    host.inject_release(egui::ViewportId::ROOT, Some(pos), Released::Button(PointerButton::Secondary));
    settle(app, &host);
}

/// Ctrl+Alt primary drag from `from` to `to`.
fn ctrl_alt_drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let m = ctrl_alt();
    testing::press(app, from, m);
    let step = |k: f64| [from[0] + (to[0] - from[0]) * k / 2.0, from[1] + (to[1] - from[1]) * k / 2.0];
    for k in 1..=2 {
        testing::move_to(app, step(f64::from(k)), m);
    }
    testing::release(app, to, m);
}

/// In Block mode neither chord resizes: size and hardness stay, nothing is erased, no history state is added and no menu
/// opens. In Pencil mode both resize.
#[test]
fn block_mode_resizes_nothing_and_pencil_mode_still_resizes() {
    let mut app = eraser("block");
    let (size0, hard0, h0, j0) = (app.session.tools.brush.size, app.session.tools.brush.hardness, history(&app), app.session.journal.len());
    assert!(PaintResize::takes(&app, PointerButton::Secondary, mods_of(alt())), "Block mode still claims Alt+right");
    assert!(PaintResize::takes(&app, PointerButton::Primary, mods_of(ctrl_alt())), "Block mode still claims Ctrl+Alt");

    for (chord, drag) in [("Alt+right", alt_right_drag as Drag), ("Ctrl+Alt", ctrl_alt_drag)] {
        drag(&mut app, [20.0, 20.0], [50.0, 40.0]);
        assert!(!app.brush_resize.active(), "{chord}: no resize stayed active");
        assert_eq!(app.session.tools.brush.size, size0, "{chord}: size unchanged");
        assert_eq!(app.session.tools.brush.hardness, hard0, "{chord}: hardness unchanged");
        assert_eq!(history(&app), h0, "{chord}: no history state");
        assert!(!erased_since(&app, j0), "{chord}: erased nothing");
        assert!(app.ui.brush_picker.is_none(), "{chord}: no brush picker");
        assert!(app.ui.canvas_tool_menu.is_none(), "{chord}: no mode menu");
    }

    app.ui.tool_options.eraser_mode = "pencil".into();
    for (chord, drag) in [("Alt+right", alt_right_drag as Drag), ("Ctrl+Alt", ctrl_alt_drag)] {
        app.run("tools.setBrush", json!({"brush": {"size": 40}})).unwrap();
        drag(&mut app, [20.0, 20.0], [50.0, 20.0]);
        assert!(app.session.tools.brush.size > 40.0, "{chord}: pencil mode grows the brush");
    }
}
