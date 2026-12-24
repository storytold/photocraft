//! ⌥ (Alt) with the Magic Eraser is the Eyedropper, as with the Brush and the Background Eraser
//! (#11998): a click sets the foreground colour, erases nothing and adds no history state, and the
//! cursor is the Eyedropper's while ⌥ is held. The tool stays the Magic Eraser. Driven through the
//! real canvas input (`canvas::testing`).

use craft::behavior::Cursor;
use craft::keymap::Mods;
use egui::Modifiers;
use serde_json::json;

use super::alt_samples;
use crate::PhotocraftApp;
use crate::canvas::testing::click;
use crate::canvas::{ToolEvent, tool_event_response};
use crate::state::Tool;

/// 200 × 100, white Background, a pixel layer red on the left half and green on the right
/// (active), blue foreground and white background colour, the Magic Eraser active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff", "background": "#ffffff"})).unwrap();
    app.ui.tool = Tool::MagicEraser;
    app.sync_views();
    app
}

fn rgb(c: [f32; 4]) -> [u8; 3] {
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn alpha_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

#[test]
fn alt_click_sets_the_foreground_without_erasing() {
    let mut app = app();
    let before = steps(&app);
    click(&mut app, [150.0, 50.0], Modifiers::ALT);
    assert_eq!(rgb(app.session.tools.foreground), [0, 255, 0], "⌥-click picked the green");
    assert_eq!(rgb(app.session.tools.background), [255, 255, 255], "the background colour stays");
    assert_eq!(steps(&app), before, "no history state");
    assert!(alpha_at(&app, 150, 50) > 0.0, "nothing erased");
    assert_eq!(app.ui.tool, Tool::MagicEraser, "the tool stays the Magic Eraser");
}

/// The same click without ⌥ erases: the driver reaches the real tool.
#[test]
fn a_click_without_alt_still_erases() {
    let mut app = app();
    let before = steps(&app);
    click(&mut app, [150.0, 50.0], Modifiers::NONE);
    assert_eq!(rgb(app.session.tools.foreground), [0, 0, 255], "the foreground stays");
    assert!(steps(&app) > before, "the click added a history state");
    assert_eq!(alpha_at(&app, 150, 50), 0.0, "the green was erased");
}

fn cursor(app: &mut PhotocraftApp, mods: Modifiers) -> Option<Cursor> {
    tool_event_response(app, ToolEvent::Move { x: 150.0, y: 50.0, pressure: 1.0 }, mods).cursor
}

/// While ⌥ is held the cursor is the Eyedropper tool's own.
#[test]
fn alt_shows_the_eyedropper_cursor() {
    let mut eyedropper = app();
    eyedropper.ui.tool = Tool::Eyedropper;
    let pipette = cursor(&mut eyedropper, Modifiers::NONE);
    assert!(pipette.is_some());
    let mut app = app();
    let own = cursor(&mut app, Modifiers::NONE);
    assert_eq!(cursor(&mut app, Modifiers::ALT), pipette, "⌥: the Eyedropper's cursor");
    assert_ne!(own, pipette, "without ⌥: the Magic Eraser's own cursor");
}

/// Control+⌥ (not measured) is not the Eyedropper: it keeps today's behaviour.
#[test]
fn ctrl_alt_is_not_sampling() {
    assert!(alt_samples(Tool::MagicEraser, Mods::ALT));
    assert!(!alt_samples(Tool::MagicEraser, Mods { ctrl: true, ..Mods::ALT }));
}
