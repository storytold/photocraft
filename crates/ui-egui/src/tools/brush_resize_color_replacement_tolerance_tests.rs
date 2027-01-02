//! #17760: Color Replacement has no opacity, so the Ctrl+Alt+drag (Alt+right-drag) readout's
//! "Opacity" row is its Tolerance, as in the reference application. With "Vary Round Brush Hardness
//! on HUD" on the row is a third one beside Hardness; with it off the level row reads and changes
//! the Tolerance at 0.25 % per screen point, down raising it. The gesture paints nothing and adds no
//! history state.

use serde_json::json;

use super::*;

use crate::canvas::{ToolEvent, testing};

/// A 200 x 100 red document at 100 % zoom with Color Replacement active, a green foreground, a 40 px, 50 % hard, 100 % opaque
/// brush, and "Vary Round Brush Hardness on HUD" set to `vary`. The window is made a Mac's: off
/// macOS the host reports Ctrl as the command key, and the Ctrl+Alt chord needs Ctrl its own key.
fn app(vary: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "#ff0000"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#00ff00", "background": "#0000ff"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.5, "opacity": 1.0}})).unwrap();
    app.run("prefs.set", json!({"path": "tools.varyRoundBrushHardnessOnHud", "value": vary})).unwrap();
    app.ui.tool = Tool::ColorReplacement;
    app.sync_views();
    testing::on_a_mac(&app);
    app
}

fn chord() -> egui::Modifiers {
    egui::Modifiers { alt: true, ctrl: true, ..Default::default() }
}

/// The rows the readout asked for at `ev`, as (label, value) pairs.
fn readout(app: &mut PhotocraftApp, ev: ToolEvent) -> Vec<(String, String)> {
    crate::canvas::tool_event_response(app, ev, chord())
        .readout
        .map(|r| r.rows.into_iter().map(|(label, value)| (label.as_str().to_owned(), value)).collect())
        .unwrap_or_default()
}

/// One whole drag from the middle of the canvas, `dy` screen points down (up when negative).
fn drag_vertically(app: &mut PhotocraftApp, dy: f64) {
    readout(app, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    readout(app, ToolEvent::Move { x: 100.0, y: 50.0 + dy, pressure: 1.0 });
    readout(app, ToolEvent::Up { x: 100.0, y: 50.0 + dy });
}

/// With the preference on (its default) the third row, labelled Opacity, reads the Tolerance, and vertical movement
/// changes the hardness only.
#[test]
fn the_opacity_row_reads_the_tolerance_and_a_drag_leaves_it() {
    let mut a = app(true);
    a.ui.tool_options.cr_tolerance = 70.0;
    let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    let want = vec![("Diameter:".to_owned(), "40 px".to_owned()), ("Hardness:".to_owned(), "50%".to_owned()), ("Opacity:".to_owned(), "70%".to_owned())];
    assert_eq!(got, want, "the Opacity row shows the Tolerance");
    readout(&mut a, ToolEvent::Move { x: 100.0, y: 90.0, pressure: 1.0 });
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 90.0 });
    assert!(a.session.tools.brush.hardness > 0.5, "the hardness changed");
    assert_eq!(a.ui.tool_options.cr_tolerance, 70.0, "the Tolerance stays");
}

/// With the preference off the level row is the Tolerance, 0.25 % per screen point,
/// down raising it, clamped at 0 and 100; the hardness and the brush opacity stay, no colour is replaced and no history
/// state added.
#[test]
fn with_the_preference_off_vertical_movement_changes_the_tolerance() {
    let mut a = app(false);
    let history = a.session.active().unwrap().history.entries().len();
    let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    assert_eq!(got, vec![("Diameter:".to_owned(), "40 px".to_owned()), ("Opacity:".to_owned(), "30%".to_owned())], "two rows");
    let down = readout(&mut a, ToolEvent::Move { x: 100.0, y: 100.0, pressure: 1.0 });
    assert_eq!(down[1].1, "43%", "the row follows the drag");
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 100.0 });
    assert_eq!(a.ui.tool_options.cr_tolerance, 43.0, "50 points down from 30");

    drag_vertically(&mut a, -100.0);
    assert_eq!(a.ui.tool_options.cr_tolerance, 18.0, "100 points up from 43");
    drag_vertically(&mut a, 400.0);
    assert_eq!(a.ui.tool_options.cr_tolerance, 100.0, "400 points down from 18 clamp at 100");
    drag_vertically(&mut a, -600.0);
    assert_eq!(a.ui.tool_options.cr_tolerance, 0.0, "600 points up from 100 clamp at 0");

    assert_eq!(a.session.tools.brush.hardness, 0.5, "the hardness stays");
    assert_eq!(a.session.tools.brush.opacity, 1.0, "the brush opacity stays");
    let st = a.session.active().unwrap();
    assert_eq!(st.history.entries().len(), history, "no history state");
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(surface.pixel(100, 50), surface.pixel(0, 0), "no colour replaced");
}
