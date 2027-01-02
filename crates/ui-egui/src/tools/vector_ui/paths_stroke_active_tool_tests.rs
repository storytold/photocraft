//! #29327: a plain click on the Paths panel's stroke button strokes with the active tool when it is
//! one of the Stroke Path dialog's Tool list (Eraser, Pencil, Smudge, Clone Stamp, …), and with
//! the tool confirmed last in the dialog otherwise (the Brush until a tool is confirmed). The
//! Simulate Pressure confirmed last in the dialog applies in both cases. The click changes neither
//! the active tool nor what the dialog remembers. Alt+click and the Stroke Path… menu entries work
//! as today, and `path.stroke` called directly keeps its behaviour.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use super::paths_panel::apply;
use crate::PhotocraftApp;
use crate::canvas_tool_menu::pen_dialogs;
use crate::canvas_tool_menu::tests::{confirm_hosted, hosted};
use crate::direct_select::PathRef;
use crate::state::Tool;
use crate::tools::brush_refusal::brush_refusal_alert_tests::alerts;

/// A 200×200 document with an opaque red pixel layer and a straight open Work Path across it at
/// y = 100 from x = 40 to x = 160.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000", "opacity": 100})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[40, 100], [160, 100]]}]}})).unwrap();
    app
}

/// Picks `tool`, as a frame after the click does.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(app);
}

/// A plain click on the stroke button; it must record exactly one new `path.stroke`.
fn stroke_click(app: &mut PhotocraftApp) {
    let before = last_stroke_count(app);
    apply(app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Work], Mods::NONE));
    assert_eq!(last_stroke_count(app), before + 1, "the click ran one new path.stroke");
}

/// The parameters of the last `path.stroke` command the panel ran.
fn last_stroke_params(app: &PhotocraftApp) -> Value {
    app.session.journal.iter().rev().find(|(id, _)| id == "path.stroke").map(|(_, p)| p.clone()).expect("a path.stroke ran")
}

fn last_stroke_count(app: &PhotocraftApp) -> usize {
    app.session.journal.iter().filter(|(id, _)| id == "path.stroke").count()
}

fn layer_rgba(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

#[test]
fn a_plain_click_strokes_with_the_active_eraser_not_the_brush() {
    let mut app = app();
    pick(&mut app, Tool::Eraser);
    let before = layer_rgba(&app, 100, 100);
    assert_eq!(before, [1.0, 0.0, 0.0, 1.0], "the filled red pixel at the path");
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["tool"], "eraser", "the click strokes with the active Eraser");
    let after = layer_rgba(&app, 100, 100);
    assert!(after[3] < before[3], "the Eraser erased the pixel along the path, got {after:?}");
    assert_eq!(app.ui.tool, Tool::Eraser, "the active tool stays active");
}

#[test]
fn a_plain_click_strokes_with_the_active_pencil() {
    let mut app = app();
    pick(&mut app, Tool::Pencil);
    pick(&mut app, Tool::Pen);
    app.ui.tool = Tool::Pencil;
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["tool"], "pencil", "the click strokes with the active Pencil");
}

#[test]
fn a_tool_outside_the_list_strokes_with_the_remembered_tool_brush() {
    for tool in [Tool::Move, Tool::Gradient] {
        let mut app = app();
        pick(&mut app, tool);
        stroke_click(&mut app);
        assert_eq!(last_stroke_params(&app)["tool"], "brush", "{tool:?}: the dialog remembers no tool yet, so the Brush");
        assert_eq!(app.ui.tool, tool, "{tool:?}: the active tool stays active");
    }
}

#[test]
fn a_tool_outside_the_list_strokes_with_the_tool_confirmed_in_the_dialog() {
    let mut app = app();
    let ctx = app.ctx().clone();
    pen_dialogs::open(&mut app, "path.stroke", "work");
    hosted(&mut app).set_field("tool", "pencil".into());
    confirm_hosted(&mut app, &ctx);
    pick(&mut app, Tool::Move);
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["tool"], "pencil", "Move is not in the list: the click strokes with the confirmed Pencil");
    assert_eq!(app.ui.tool, Tool::Move, "the active tool stays active");
    pen_dialogs::open(&mut app, "path.stroke", "work");
    assert_eq!(hosted(&mut app).fields().text("tool"), Some("pencil"), "the dialog opens with the confirmed Pencil");
}

#[test]
fn a_plain_click_with_clone_stamp_and_no_source_alerts_and_runs_no_stroke() {
    let mut app = app();
    pick(&mut app, Tool::CloneStamp);
    let before = last_stroke_count(&app);
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Work], Mods::NONE));
    assert_eq!(last_stroke_count(&app), before, "no stroke ran without a source");
    let opened = alerts(&app);
    assert_eq!(opened.len(), 1, "the Clone Stamp's no-source alert opened: {opened:?}");
    assert!(opened[0].contains("area to clone has not been defined"), "the Clone Stamp alert: {:?}", opened[0]);
    assert!(!app.ui.status_error, "the alert replaces the status-bar error: {}", app.ui.status);
}

/// The Stroke Path dialog's tool field is remembered from a dialog confirmation: opening after a
/// plain click shows the same tool it showed before, and the active tool does not leak into it.
#[test]
fn the_click_changes_neither_the_active_tool_nor_the_dialog() {
    let mut app = app();
    let ctx = app.ctx().clone();
    // Confirm the dialog once with Simulate Pressure on, so the dialog has a saved value.
    pen_dialogs::open(&mut app, "path.stroke", "work");
    hosted(&mut app).set_field("simulatePressure", true.into());
    confirm_hosted(&mut app, &ctx);
    pick(&mut app, Tool::Eraser);
    // What the dialog opens with while the Eraser is active: the default tool, not the active one,
    // and the confirmed Simulate Pressure.
    pen_dialogs::open(&mut app, "path.stroke", "work");
    let shown_before = hosted(&mut app).fields().clone();
    assert_eq!(shown_before.text("tool"), Some("brush"), "the dialog does not follow the active Eraser");
    assert_eq!(shown_before.bool("simulatePressure"), Some(true), "the dialog shows the confirmed Simulate Pressure");
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx), "dialog closed");
    stroke_click(&mut app);
    assert_eq!(app.ui.tool, Tool::Eraser, "the active tool stays active");
    pen_dialogs::open(&mut app, "path.stroke", "work");
    let shown_after = hosted(&mut app).fields().clone();
    assert_eq!(shown_after.text("tool"), Some("brush"), "a plain click does not change what the dialog shows");
    assert_eq!(shown_after.bool("simulatePressure"), Some(true), "nor its confirmed Simulate Pressure");
}

#[test]
fn the_remembered_simulate_pressure_applies_to_a_plain_click() {
    let mut app = app();
    let ctx = app.ctx().clone();
    pick(&mut app, Tool::Eraser);
    // Confirm the dialog with Simulate Pressure on.
    pen_dialogs::open(&mut app, "path.stroke", "work");
    hosted(&mut app).set_field("simulatePressure", true.into());
    confirm_hosted(&mut app, &ctx);
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["simulatePressure"], true, "on: the click passes it on");
    assert_eq!(last_stroke_params(&app)["tool"], "eraser", "and still uses the active Eraser");
    // Confirm it off: the next click strokes without it.
    pen_dialogs::open(&mut app, "path.stroke", "work");
    hosted(&mut app).set_field("simulatePressure", false.into());
    confirm_hosted(&mut app, &ctx);
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["simulatePressure"], false, "off: the click passes it off");
}

#[test]
fn the_remembered_simulate_pressure_applies_with_another_tool_active() {
    let mut app = app();
    let ctx = app.ctx().clone();
    pen_dialogs::open(&mut app, "path.stroke", "work");
    hosted(&mut app).set_field("simulatePressure", true.into());
    confirm_hosted(&mut app, &ctx);
    pick(&mut app, Tool::Move);
    stroke_click(&mut app);
    assert_eq!(last_stroke_params(&app)["tool"], "brush", "any other tool: the remembered tool, the Brush");
    assert_eq!(last_stroke_params(&app)["simulatePressure"], true, "the remembered Simulate Pressure applies too");
}

#[test]
fn alt_click_and_the_stroke_path_menu_entry_still_work() {
    let mut app = app();
    let ctx = app.ctx().clone();
    // Alt+click opens the dialog.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Stroke, vec![PathRef::Work], Mods::ALT));
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "Alt+click opens the Stroke Path dialog");
    confirm_hosted(&mut app, &ctx);
    assert_eq!(last_stroke_params(&app)["tool"], "brush", "the dialog's default tool strokes");
    // Stroke Path… from the path's menu opens the dialog too.
    apply(&mut app, PathsEvent::command(PathsCommands::StrokePath, Some(PathRef::Work)));
    assert!(app.framework.dialogs.is_open::<HostedParamDialog>(), "Stroke Path… opens the dialog");
    let before = last_stroke_count(&app);
    confirm_hosted(&mut app, &ctx);
    assert_eq!(last_stroke_count(&app), before + 1, "confirming the dialog ran the stroke");
}

#[test]
fn the_command_path_stroke_called_directly_keeps_its_behaviour() {
    let mut app = app();
    pick(&mut app, Tool::Eraser);
    // No `tool`: the command's own default is the Brush, not the active tool.
    app.run("path.stroke", json!({"name": "work"})).unwrap();
    assert_eq!(last_stroke_params(&app)["tool"], json!(null), "the command got no tool and used its own default");
    // Explicit tool still works.
    app.run("path.stroke", json!({"name": "work", "tool": "eraser"})).unwrap();
    assert_eq!(last_stroke_params(&app)["tool"], "eraser", "an explicit tool is honoured");
}
