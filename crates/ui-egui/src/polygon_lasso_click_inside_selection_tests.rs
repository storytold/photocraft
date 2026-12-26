//! The Polygonal Lasso pressed inside the selection (#18116), as measured in the reference application: in New mode,
//! with no outline open, a click deselects ("Deselect", no outline) and a drag moves the selection outline ("Move
//! Selection", the pixels stay). A first click outside the selection, and the Add, Subtract and Intersect modes, start an
//! outline as before. The move cursor over the selection is in `move_selection_cursor_tests`. Driven through the real canvas.

use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// The measured selection: 400,100 to 600,300.
const SELECTED: Rect = Rect::new(400, 100, 600, 300);

/// An 800 x 500 document with an opaque red block on its own layer, selected, and the Polygonal Lasso.
fn selected() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 500})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": SELECTED.x0, "y": SELECTED.y0, "width": SELECTED.width(), "height": SELECTED.height()})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.ui.tool = Tool::PolygonLasso;
    app
}

fn click(app: &mut PhotocraftApp, p: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, mods);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

fn selection(app: &PhotocraftApp) -> Option<Rect> {
    let st = app.session.active()?;
    st.doc.selection.as_ref().map(|s| s.content_bounds()).filter(|b| !b.is_empty())
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active()?.history.entries().last().map(ToString::to_string)
}

fn alpha_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)[3]
}

fn outline_open(app: &PhotocraftApp) -> bool {
    app.canvas_tools.selection.outline_open()
}

#[test]
fn in_new_mode_a_drag_inside_the_selection_moves_its_outline_and_a_click_deselects() {
    let mut app = selected();
    let before = steps(&app);
    drag(&mut app, [500.0, 200.0], [550.0, 250.0], Modifiers::NONE);
    assert_eq!(selection(&app), Some(Rect::new(450, 150, 650, 350)), "the outline moved by the drag");
    assert!(!outline_open(&app), "no outline was opened");
    assert_eq!(steps(&app), before + 1, "one step");
    assert_eq!(last_step(&app).as_deref(), Some("Move Selection"));
    assert_eq!(alpha_at(&app, 420, 120), 1.0, "the pixels stay where they were");
    assert_eq!(alpha_at(&app, 620, 320), 0.0, "nothing was painted where the outline went");

    click(&mut app, [500.0, 200.0], Modifiers::NONE);
    assert_eq!(selection(&app), None, "the click deselects");
    assert!(!outline_open(&app), "no outline was opened");
    assert_eq!(steps(&app), before + 2, "one step");
    assert_eq!(last_step(&app).as_deref(), Some("Deselect"));
}

#[test]
fn a_click_outside_and_the_other_modes_start_an_outline_and_keep_the_selection() {
    let mut app = selected();
    let before = steps(&app);
    // A first click outside in New mode; inside, the options bar's other modes, and Shift and Alt at the click in New mode.
    let cases = [
        (0, Modifiers::NONE, [100.0, 400.0]),
        (1, Modifiers::NONE, [500.0, 200.0]),
        (2, Modifiers::NONE, [450.0, 250.0]),
        (3, Modifiers::NONE, [550.0, 150.0]),
        (0, Modifiers::SHIFT, [450.0, 150.0]),
        (0, Modifiers::ALT, [550.0, 250.0]),
    ];
    for (bar, mods, at) in cases {
        app.ui.set_selection_mode(bar);
        click(&mut app, at, mods);
        assert!(outline_open(&app), "mode {bar}, {mods:?}: the click starts an outline");
        assert_eq!(selection(&app), Some(SELECTED), "mode {bar}, {mods:?}: the selection stays");
        assert_eq!(steps(&app), before, "mode {bar}, {mods:?}: nothing recorded");
        crate::canvas::testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
        assert!(!outline_open(&app), "Escape ends the outline for the next case");
    }
}
