//! #27206: Ctrl (Command on the Mac) with the Freeform Pen is the temporary Direct Selection tool also in a document
//! without a path: a drag draws nothing and the pointer is the hollow arrow. A trace already begun keeps the pen.

use craft::behavior::{Cursor, PaintedCursor};
use craft::draw::ui::VectorMode;
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const HOLLOW: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::arrow(true)));
const CROSSHAIR: Option<Cursor> = Some(Cursor::Painted(PaintedCursor::Crosshair));

fn app(mode: VectorMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::FreeformPen;
    app.ui.extras.snap = false;
    app.ui.tool_options.vector_mode = mode;
    app
}

/// A bent drag pressed with `pressed` held, then moved and released with `held`.
fn stroke(app: &mut PhotocraftApp, pressed: Modifiers, held: Modifiers) {
    testing::press(app, [60.0, 60.0], pressed);
    for at in [[120.0, 90.0], [180.0, 80.0], [240.0, 150.0]] {
        testing::move_to(app, at, held);
    }
    testing::release(app, [240.0, 150.0], held);
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

#[test]
fn a_ctrl_drag_without_a_path_draws_nothing() {
    for mode in [VectorMode::Path, VectorMode::Shape] {
        // Ctrl released during the drag does not hand the press back to the pen.
        for held in [Modifiers::COMMAND, Modifiers::NONE] {
            let mut app = app(mode);
            let before = (history(&app), layers(&app));
            stroke(&mut app, Modifiers::COMMAND, held);
            assert!(app.session.active().unwrap().doc.work_path.is_none(), "{mode:?}, {held:?}: no path");
            assert_eq!((history(&app), layers(&app)), before, "{mode:?}, {held:?}: no history step and no layer");

            stroke(&mut app, Modifiers::NONE, Modifiers::NONE);
            assert_eq!(history(&app), before.0 + 1, "{mode:?}, {held:?}: the next plain drag draws");
        }
    }
}

#[test]
fn ctrl_pressed_during_a_trace_keeps_the_trace() {
    let mut plain = app(VectorMode::Path);
    stroke(&mut plain, Modifiers::NONE, Modifiers::NONE);
    let mut late = app(VectorMode::Path);
    stroke(&mut late, Modifiers::NONE, Modifiers::COMMAND);
    let path = |app: &PhotocraftApp| app.session.active().unwrap().doc.work_path.clone();
    assert!(path(&plain).is_some(), "the plain drag draws");
    assert_eq!(path(&late), path(&plain), "the trace goes on to the release");
}

/// The cursor the tool asked for, over empty canvas with `mods` held.
fn cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, mods: Modifiers) -> Option<Cursor> {
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref()?.cursor.clone()
}

#[test]
fn ctrl_shows_the_hollow_arrow_unless_the_cursor_is_precise() {
    let mut h = harness(Tool::FreeformPen);
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    let nib = cursor(&mut h, Modifiers::NONE);
    assert_ne!(nib, HOLLOW);
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), HOLLOW, "hovering");

    let at = crate::guide_cursor_tests::screen(&h, 100.0, 150.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND };
    h.event(button(true));
    h.run_steps(1);
    hover(&mut h, 160.0, 180.0, Modifiers::COMMAND);
    let dragging = h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone());
    assert_eq!(dragging, HOLLOW, "dragging");
    h.event(button(false));
    h.run_steps(2);
    assert_eq!(cursor(&mut h, Modifiers::NONE), nib, "released: the nib again");

    WindowHost::of(&h.ctx).set_caps_lock(Some(true));
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), CROSSHAIR, "Caps Lock");
    WindowHost::of(&h.ctx).set_caps_lock(Some(false));
    h.state_mut().run("prefs.set", json!({"path": "cursors.other", "value": "precise"})).unwrap();
    assert_eq!(cursor(&mut h, Modifiers::COMMAND), CROSSHAIR, "Precise cursors");
}
