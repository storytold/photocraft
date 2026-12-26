//! #11807: while a Perspective Crop quad is pending, Undo's key and the tool letters run nothing, as in Photoshop: the
//! history and the tool stay until the quad is applied or cancelled. Corners still being clicked keep both keys, and so
//! does Redo. Keys and buttons go in as window events, so they reach the runtime and come back as fired commands.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;

use super::*;
use crate::canvas::testing;

type App = Harness<'static, Box<PhotocraftApp>>;

/// A 400 × 300 document with two steps in its history (new layers), shown at 100 %, with the Perspective Crop tool.
fn harness() -> App {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        for name in ["first", "second"] {
            app.run("layer.new.layer", json!({"name": name})).unwrap();
        }
        app.ui.tool = Tool::PerspectiveCrop;
        app.ui.extras.snap = false;
        app
    });
    h.run_steps(8);
    tap(&mut h, Key::Num0, Modifiers::COMMAND | Modifiers::ALT);
    h.run_steps(2);
    h
}

/// The platform's modifiers for `Cmd` (⌘ on the Mac, Ctrl elsewhere), as egui-winit reports them.
fn platform(m: Modifiers) -> Modifiers {
    let mut out = Modifiers { alt: m.alt, shift: m.shift, ctrl: m.ctrl, ..Default::default() };
    if m.command {
        out.command = true;
        if cfg!(target_os = "macos") {
            out.mac_cmd = true;
        } else {
            out.ctrl = true;
        }
    }
    out
}

/// A quick press and release in one frame (a tool letter held across frames springs, #2672).
fn tap(h: &mut App, k: Key, m: Modifiers) {
    let m = platform(m);
    h.input_mut().events.extend([
        Event::ModifiersChanged(m),
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: m },
    ]);
    h.run_steps(1);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    // The runtime takes the key in the first frame and the app runs the command it fired in the next.
    h.run_steps(2);
}

/// A letter held over several frames, with key repeats, then let go.
fn hold(h: &mut App, k: Key) {
    h.event(Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for _ in 0..3 {
        h.event(Event::Key { key: k, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.event(Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn screen(h: &App, p: [f64; 2]) -> Pos2 {
    testing::to_screen(h.state(), p)
}

fn press(h: &mut App, p: [f64; 2], pressed: bool) {
    let pos = screen(h, p);
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// A drag from `from` to `to` in document px.
fn drag(h: &mut App, from: [f64; 2], to: [f64; 2]) {
    press(h, from, true);
    for t in [0.25, 0.5, 0.75, 1.0] {
        let p = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
        h.event(Event::PointerMoved(screen(h, p)));
        h.run_steps(1);
    }
    press(h, to, false);
    h.run_steps(2);
}

/// A click at `p`: one corner of a clicked quad.
fn click(h: &mut App, p: [f64; 2]) {
    press(h, p, true);
    press(h, p, false);
    h.run_steps(2);
}

/// Drags a box: a pending quad.
fn draw_quad(h: &mut App) {
    drag(h, [40.0, 30.0], [360.0, 270.0]);
    assert!(quad(h.state()).is_some(), "the drag made a quad");
}

fn steps(h: &App) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// One session after another in one app: the rule asks only whether a finished quad is there.
#[test]
fn only_a_finished_quad_keeps_undo_and_the_tool_letters_from_running() {
    let mut h = harness();
    click(&mut h, [40.0, 30.0]);
    click(&mut h, [360.0, 30.0]);
    assert!(pending(h.state()) && quad(h.state()).is_none(), "two corners, no quad yet");
    let before = steps(&h);
    tap(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(steps(&h) < before, "Undo ran");
    tap(&mut h, Key::V, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Move, "V picked the Move tool");

    h.state_mut().ui.tool = Tool::PerspectiveCrop;
    h.run_steps(2);
    draw_quad(&mut h);
    let (before, q) = (steps(&h), quad(h.state()));
    assert!(before > 0, "a step to undo");
    tap(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(steps(&h), before, "the history is unchanged");
    // A tool's own letter, and the Crop group's plain and with Shift.
    for (k, m) in [(Key::V, Modifiers::NONE), (Key::C, Modifiers::SHIFT), (Key::C, Modifiers::NONE)] {
        tap(&mut h, k, m);
        assert_eq!(h.state().ui.tool, Tool::PerspectiveCrop, "{k:?} {m:?} leaves the tool");
    }
    // A held letter (the spring-loaded tool) changes nothing either, nor after it is let go.
    hold(&mut h, Key::V);
    assert_eq!(h.state().ui.tool, Tool::PerspectiveCrop);
    assert!(h.state().ui.spring.is_none(), "no temporary tool");
    assert_eq!(quad(h.state()), q, "the quad stays as it was");
    tap(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(steps(&h) > before, "Redo ran");
    assert_eq!(quad(h.state()), q);

    cancel(h.state_mut());
    h.run_steps(2);
    tap(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(steps(&h), before, "a cancelled quad gives Undo back");
}
