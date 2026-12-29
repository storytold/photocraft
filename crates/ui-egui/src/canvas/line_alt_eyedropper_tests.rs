//! #13245: with the Line tool ⌥ (Alt) at the press picks the Fill as with the other shape tools
//! (`rectangle_alt_eyedropper_tests`), but ⇧⌥ at the press was not measured and keeps drawing.

use craft::keymap::Mods;
use egui::Modifiers;
use serde_json::json;

use super::shape_alt_samples;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const BLACK: [u8; 3] = [0, 0, 0];
/// A point on the red layer.
const ON_RED: [f64; 2] = [200.0, 175.0];
const ALT: Mods = Mods { alt: true, ..Mods::NONE };

/// The issue's test document: 800 × 600, white Background, a red (220,30,30) pixel layer at 100,100 to 300,250
/// (active), black foreground, the Line tool in Shape mode.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Line;
    app
}

/// History states and layers: what a drawn line would change.
fn document_state(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().unwrap();
    (st.history.past_len(), st.doc.layers.len())
}

/// The foreground colour in 8-bit RGB.
fn foreground(app: &PhotocraftApp) -> [u8; 3] {
    let c = app.session.tools.foreground;
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

/// Press at `from` with `press` held, move to `to` with `rest`, release there with `rest`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, rest);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, rest);
}

/// ⇧⌥ at the press was not measured for the Line tool: it keeps drawing, as before.
#[test]
fn shift_alt_at_the_press_keeps_drawing() {
    let mut app = app();
    let layers = document_state(&app).1;
    assert!(!shape_alt_samples(&mut app, Mods { shift: true, ..ALT }, ON_RED[0], ON_RED[1]));
    drag(&mut app, ON_RED, [260.0, 175.0], Modifiers::SHIFT | Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT);
    assert_eq!(foreground(&app), BLACK, "nothing sampled");
    assert_eq!(document_state(&app).1, layers + 1, "a line was drawn");
}
