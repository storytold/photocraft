//! #20341: the Selection Brush's keys and special inputs, as measured in the reference application:
//! Escape ends a stroke and keeps what it painted, Enter is ignored during a stroke and otherwise
//! puts the keyboard in the options bar's Opacity field, the bracket keys step this tool's own tip,
//! Space pans, Caps Lock shows the precise crosshair, pen pressure changes nothing, and in Quick
//! Mask a stroke makes a selection instead of painting the mask.

use craft::behavior::{Cursor, PaintedCursor};
use craft::keymap::Key as HostKey;
use craft::ui::runtime::focus;
use craft::ui::runtime::windows::{Released, WindowHost};
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{control, key, move_to, press, release, shown};
use crate::canvas::{ToolEvent, tool_event};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

/// An 800 x 600 document with the Selection Brush picked, its brush swapped in as a frame does, at
/// a 20 px tip so the strokes below stay apart.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    pick(&mut app);
    app.session.tools.brush.size = 20.0;
    app
}

fn pick(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::SelectionBrush;
    crate::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

fn at(app: &PhotocraftApp, x: i32, y: i32) -> i32 {
    app.session.active().unwrap().doc.selection.as_ref().map_or(0, |m| (m.sample_channel(x, y, 0) * 255.0).round() as i32)
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn selection(app: &PhotocraftApp) -> Option<Vec<u8>> {
    let area = photocraft_geom::Rect::new(0, 0, 800, 600);
    app.session.active().unwrap().doc.selection.as_ref().map(|m| m.to_interleaved(area))
}

/// A drag from 200 to 400 along y = 300 with `between` pressed while the button is held at 400,
/// then on to 500 and the release there (the reference's measuring stroke).
fn drag_with_key_at_400(app: &mut PhotocraftApp, between: Key) {
    press(app, [200.0, 300.0], Modifiers::NONE);
    move_to(app, [300.0, 300.0], Modifiers::NONE);
    move_to(app, [400.0, 300.0], Modifiers::NONE);
    key(app, between, Modifiers::NONE);
    move_to(app, [450.0, 300.0], Modifiers::NONE);
    move_to(app, [500.0, 300.0], Modifiers::NONE);
    release(app, [500.0, 300.0], Modifiers::NONE);
    app.sync_views();
}

#[test]
fn escape_during_a_stroke_keeps_it_up_to_there_and_the_rest_paints_nothing() {
    let mut app = app();
    let before = steps(&app);
    drag_with_key_at_400(&mut app, Key::Escape);
    assert_eq!(steps(&app), before + 1, "one step");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Selection Brush"));
    assert_eq!((at(&app, 200, 300), at(&app, 300, 300), at(&app, 400, 300)), (255, 255, 255), "the stroke up to the key is kept");
    assert_eq!((at(&app, 450, 300), at(&app, 500, 300)), (0, 0), "the rest of the drag selects nothing");
}

#[test]
fn escape_with_no_stroke_changes_nothing() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    let (before, mask) = (steps(&app), selection(&app));
    assert!(mask.is_some());
    key(&mut app, Key::Escape, Modifiers::NONE);
    assert_eq!(steps(&app), before, "no step");
    assert_eq!(selection(&app), mask, "the selection stays");
}

#[test]
fn enter_during_a_stroke_is_ignored() {
    let mut app = app();
    let before = steps(&app);
    drag_with_key_at_400(&mut app, Key::Enter);
    assert_eq!(steps(&app), before + 1, "one step, at the release");
    assert_eq!((at(&app, 300, 300), at(&app, 450, 300), at(&app, 500, 300)), (255, 255, 255), "the stroke goes on to the release");
    assert!(!app.ui.focus_selection_brush_opacity, "no jump to the options bar mid-stroke");
}

#[test]
fn enter_with_no_stroke_puts_the_keyboard_in_opacity_with_its_value_selected() {
    let mut doc = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    doc.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    doc.run("select.all", json!({})).unwrap();
    let mut h = app_harness(doc);
    let ctx = h.ctx.clone();
    let (set, _) = crate::control::ControlRequest::new("ui.set", json!({"tool": "selectionBrush"}));
    let _ = crate::control::handle(h.state_mut(), &ctx, &set);
    h.run_steps(3);
    let before = h.state().session.active().unwrap().history.past_len();
    assert!(focus::focused_rec(&h.ctx).is_none_or(|r| !r.stop.text), "no field has the keyboard yet");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(focus::focused_rec(&h.ctx).is_some_and(|r| r.stop.text), "a text field has the keyboard");
    // Typing replaces the selected value: "50" makes 50 %, not 10050 clamped to 100.
    h.event(egui::Event::Text("50".into()));
    h.run_steps(1);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    let st = h.state();
    assert!((st.session.tools.brush.opacity - 0.5).abs() < 1e-4, "Opacity took the typed value: {}", st.session.tools.brush.opacity);
    assert_eq!(st.ui.tool, Tool::SelectionBrush);
    assert!(st.session.active().unwrap().doc.selection.is_some(), "the selection stays");
    assert_eq!(st.session.active().unwrap().history.past_len(), before, "Enter adds no history step");
}

#[test]
fn bracket_keys_step_this_tools_own_size_and_hardness() {
    let mut app = app();
    // The Brush keeps its own tip through all of it.
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.session.tools.brush.size = 13.0;
    app.session.tools.brush.hardness = 0.0;
    pick(&mut app);
    let size_after = |app: &mut PhotocraftApp, from: f32, k: Key| {
        app.session.tools.brush.size = from;
        key(app, k, Modifiers::NONE);
        app.session.tools.brush.size
    };
    assert!(size_after(&mut app, 1.0, Key::CloseBracket) > 1.0, "] grows the tip");
    assert!(size_after(&mut app, 500.0, Key::OpenBracket) < 500.0, "[ shrinks it");
    assert_eq!(size_after(&mut app, 4950.0, Key::CloseBracket), 5000.0, "] stops at 5000 px");
    assert_eq!(size_after(&mut app, 5000.0, Key::CloseBracket), 5000.0);
    assert_eq!(size_after(&mut app, 1.0, Key::OpenBracket), 1.0, "[ stops at 1 px");
    let hardness_after = |app: &mut PhotocraftApp, from: f32, k: Key| {
        app.session.tools.brush.hardness = from;
        key(app, k, Modifiers::SHIFT);
        app.session.tools.brush.hardness
    };
    assert!((hardness_after(&mut app, 1.0, Key::OpenBracket) - 0.75).abs() < 1e-4, "{{ takes a quarter off");
    assert_eq!(hardness_after(&mut app, 0.0, Key::OpenBracket), 0.0, "and stops at 0 %");
    assert!((hardness_after(&mut app, 0.0, Key::CloseBracket) - 0.25).abs() < 1e-4, "}} adds a quarter");
    assert_eq!(hardness_after(&mut app, 1.0, Key::CloseBracket), 1.0, "and stops at 100 %");

    // Through the control channel, and the options bar's readout follows.
    app.session.tools.brush.size = 200.0;
    let _ = control(&mut app, "ui.key", json!({"key": "]"}));
    let shown = control(&mut app, "ui.inspect", json!({}));
    let size = shown.pointer("/selectionBrush/size").and_then(serde_json::Value::as_f64).expect("selectionBrush.size");
    assert!(size > 200.0, "ui.key ] grows the tip the bar shows: {size}");

    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let b = &app.session.tools.brush;
    assert_eq!((b.size, b.hardness), (13.0, 0.0), "the Brush tool's tip is unchanged");
}

#[test]
fn space_drag_pans_and_selects_nothing() {
    let mut app = app();
    shown(&mut app);
    let center = app.ui.views[0].center;
    let host = WindowHost::of(app.ctx());
    host.inject_key(egui::ViewportId::ROOT, HostKey::Space, craft::keymap::Mods::NONE, true);
    press(&mut app, [300.0, 300.0], Modifiers::NONE);
    let cursor = app.canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone());
    move_to(&mut app, [380.0, 340.0], Modifiers::NONE);
    release(&mut app, [380.0, 340.0], Modifiers::NONE);
    WindowHost::of(app.ctx()).inject_release(egui::ViewportId::ROOT, None, Released::Key(HostKey::Space));
    shown(&mut app);
    assert!(matches!(cursor, Some(Cursor::Painted(PaintedCursor::Hand))), "the Hand's cursor: {cursor:?}");
    assert_ne!(app.ui.views[0].center, center, "the view panned");
    assert!(app.session.active().unwrap().doc.selection.is_none(), "nothing selected");
    assert_eq!(app.ui.tool, Tool::SelectionBrush);
}

#[test]
fn caps_lock_shows_the_precise_crosshair() {
    let mut app = app();
    let ring = |app: &mut PhotocraftApp, x: f64| {
        move_to(app, [x, 300.0], Modifiers::NONE);
        app.canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
    };
    let plain = ring(&mut app, 300.0);
    WindowHost::of(app.ctx()).set_caps_lock(Some(true));
    let precise = ring(&mut app, 310.0);
    WindowHost::of(app.ctx()).set_caps_lock(None);
    assert!(!matches!(plain, Some(Cursor::Painted(PaintedCursor::Crosshair))), "the brush ring without Caps Lock: {plain:?}");
    assert!(matches!(precise, Some(Cursor::Painted(PaintedCursor::Crosshair))), "the crosshair with Caps Lock: {precise:?}");
}

#[test]
fn pen_pressure_changes_nothing() {
    let stroke = |pressure: [f32; 3]| {
        let mut app = app();
        tool_event(&mut app, ToolEvent::Down { x: 150.0, y: 300.0, pressure: pressure[0] }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 400.0, y: 300.0, pressure: pressure[1] }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 650.0, y: 300.0, pressure: pressure[2] }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 650.0, y: 300.0 }, Modifiers::NONE);
        selection(&app).expect("a selection")
    };
    let mouse = stroke([1.0, 1.0, 1.0]);
    let pen = stroke([0.2, 0.6, 1.0]);
    let worst = mouse.iter().zip(&pen).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst <= Some(2), "a light pen selects what the mouse does (worst {worst:?})");
}

#[test]
fn in_quick_mask_a_stroke_makes_a_selection_not_mask_paint() {
    let mut app = app();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    pick(&mut app);
    let mask = |app: &PhotocraftApp| app.session.active().unwrap().doc.quick_mask.as_ref().map(|q| q.surface.sample_channel(400, 300, 0));
    let quick_before = mask(&app);
    tool_event(&mut app, ToolEvent::Down { x: 300.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 500.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 500.0, y: 300.0 }, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::SelectionBrush, "the tool stays");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Selection Brush"));
    assert_eq!(at(&app, 400, 300), 255, "a selection over the mask view");
    assert_eq!(mask(&app), quick_before, "the mask channel is not painted");
}

#[test]
fn escape_through_the_control_channel_keeps_the_stroke_too() {
    let mut app = app();
    let events = json!([{"kind": "down", "x": 200, "y": 300}, {"kind": "move", "x": 300, "y": 300}, {"kind": "move", "x": 400, "y": 300}]);
    let _ = control(&mut app, "ui.pointer", json!({"tool": "selectionBrush", "events": events}));
    let _ = control(&mut app, "ui.key", json!({"key": "Escape"}));
    let rest = json!([{"kind": "move", "x": 500, "y": 300}, {"kind": "up", "x": 500, "y": 300}]);
    let _ = control(&mut app, "ui.pointer", json!({"tool": "selectionBrush", "events": rest}));
    app.sync_views();
    assert_eq!(at(&app, 300, 300), 255, "kept up to the key");
    assert_eq!(at(&app, 500, 300), 0, "nothing after it");
}
