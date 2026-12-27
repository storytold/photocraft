//! #27168: the Hand's pointer is the open hand before, during and after a pan, with the Hand tool
//! and with Space held over a painting tool, as the reference application shows. The middle button,
//! added during the drag, still closes the hand, so the pointer compared against is the open one.

use craft::behavior::kurbo::Point;
use egui::{CustomCursorImage, Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

/// A 400 × 300 document in the whole app with `tool` selected and the pointer over the canvas.
fn harness(tool: Tool) -> (App, Pos2) {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.ui.tool = tool;
        // No update check: a release found on the network opens a prompt over the canvas.
        app.session.edit_prefs(|p| p.general.automatically_check_updates = false);
        app
    });
    h.run_steps(8);
    let at = testing::to_screen(h.state(), [200.0, 150.0]);
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    (h, at)
}

fn button(h: &mut App, pos: Pos2, button: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
}

fn center(h: &App) -> Point {
    testing::view(h.state()).expect("the canvas shows a view").center
}

/// The image the window shows as its pointer.
fn pointer(h: &App) -> CustomCursorImage {
    h.output().platform_output.cursor_image.clone().expect("the window has a pointer image")
}

#[test]
fn the_hand_stays_open_while_the_primary_button_pans() {
    for (tool, held) in [(Tool::Hand, false), (Tool::Brush, true), (Tool::BackgroundEraser, true)] {
        let (mut h, at) = harness(tool);
        if held {
            let own = pointer(&h);
            h.event(Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
            h.run_steps(2);
            assert!(pointer(&h) != own, "{tool:?}: Space shows the Hand's pointer");
        }
        let (open, before) = (pointer(&h), center(&h));
        button(&mut h, at, PointerButton::Primary, true);
        // Frame by frame: the output keeps the last frame only, and a hand closed for one frame flickers.
        for frame in 0..2 {
            h.run_steps(1);
            assert!(pointer(&h) == open, "{tool:?}: the hand is open on the press, frame {frame}");
        }
        let mut to = at;
        for _ in 0..3 {
            to += vec2(30.0, 20.0);
            h.event(Event::PointerMoved(to));
            h.run_steps(1);
            assert!(pointer(&h) == open, "{tool:?}: the hand is open during the drag");
        }
        h.run_steps(4);
        assert!(pointer(&h) == open, "{tool:?}: the hand is open while held still");
        assert_ne!(center(&h), before, "{tool:?}: the drag pans the view");
        // Still in the drag: a middle press on its own shows the system's pointer, not a painted hand.
        button(&mut h, to, PointerButton::Middle, true);
        h.run_steps(1);
        assert!(pointer(&h) != open, "{tool:?}: the middle button closes the hand");
        button(&mut h, to, PointerButton::Middle, false);
        h.run_steps(1);
        assert!(pointer(&h) == open, "{tool:?}: the hand opens again with the middle button up");
        button(&mut h, to, PointerButton::Primary, false);
        for frame in 0..2 {
            h.run_steps(1);
            assert!(pointer(&h) == open, "{tool:?}: the hand is open after the release, frame {frame}");
        }
    }
}
