//! #17669: Switching tools forgets the Eraser's Shift-click stroke anchor.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const START: [f64; 2] = [100.75, 100.75];
const END: [f64; 2] = [200.75, 100.75];

fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 16, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.eraser_mode = "block".into();
    app.sync_views();
    testing::shown(&mut app);
    let scale = app.canvas_ppp();
    let view = &mut app.ui.views[0];
    view.zoom = scale;
    view.clear_pending();
    testing::shown(&mut app);
    assert_eq!(app.point_zoom(), 1.0, "Block tests use one canvas point per image pixel");
    app
}

fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

#[test]
fn tool_switch_then_shift_click_erases_a_separate_square() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    assert!(alpha(&app, 100, 100) < 0.1, "first click erases its square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "gap stays opaque after the first click");

    crate::tool_memory::select(&mut app, Tool::Brush);
    crate::tool_memory::select(&mut app, Tool::Eraser);
    assert!(app.last_stroke_end.is_none(), "a tool switch forgets the Shift-click anchor");

    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "Shift-click after a tool switch erases its own square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "no connecting line between the squares");
}

#[test]
fn shift_click_without_a_tool_switch_still_draws_the_line() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 100, 100) < 0.1);
    assert!(alpha(&app, 200, 100) < 0.1);
    assert!((110..=190).any(|x| alpha(&app, x, 100) < 0.1), "the connecting line is erased");
}

#[test]
fn first_shift_click_on_a_fresh_document_erases_only_the_square() {
    let mut app = document();
    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "the Shift-click square is erased");
    assert!((100..=180).all(|x| alpha(&app, x, 100) == 1.0), "nothing before the square is erased");
}

/// Presses a tool's letter key the way the shortcut runtime fires it.
fn press_tool_letter(app: &mut PhotocraftApp, tool: Tool) {
    use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
    let ctx = app.ctx().clone();
    let command = CommandRef::new(crate::tool_shortcuts::id(tool));
    crate::shortcut_dispatch::run_fired(app, &ctx, &[Fired::new(command, FireSource::Key, FirePhase::Press, 0.0)]);
    assert_eq!(app.ui.tool, tool, "the letter picked the tool");
}

#[test]
fn tool_letter_switch_then_shift_click_erases_a_separate_square() {
    let mut app = document();
    testing::click(&mut app, START, Modifiers::NONE);
    assert!(alpha(&app, 100, 100) < 0.1, "first click erases its square");

    press_tool_letter(&mut app, Tool::Brush);
    press_tool_letter(&mut app, Tool::Eraser);
    assert!(app.last_stroke_end.is_none(), "a tool letter forgets the Shift-click anchor");

    testing::click(&mut app, END, Modifiers::SHIFT);
    assert!(alpha(&app, 200, 100) < 0.1, "Shift-click after a tool letter erases its own square");
    assert!((120..=180).all(|x| alpha(&app, x, 100) == 1.0), "no connecting line between the squares");
}
