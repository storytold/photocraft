#![cfg(not(target_arch = "wasm32"))]

use super::*;
use crate::control::{self, ControlRequest, Reply};
use craft::automation::actions::{Action, ActionStep};
use photocraft_engine::actions_cmds::ActionsExt;

fn execute(app: &mut PhotocraftApp, command: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let Reply::Done(reply) = control::handle(app, &ctx, &request) else { panic!("expected an immediate result for {command}") };
    reply
}

fn choose_tool(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    crate::paint_mouse::sync_tool_brush(app);
}

fn eraser_with_brush_preset() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    choose_tool(&mut app, Tool::Brush);
    app.run("tools.setBrush", json!({"size": 5, "hardness": 0.25})).unwrap();
    choose_tool(&mut app, Tool::Eraser);
    app.run("tools.setBrush", json!({"size": 13, "hardness": 0.75, "opacity": 0.8})).unwrap();
    app.run(
        "tool.presets.new",
        json!({
            "name": "Brush Preset",
            "tool": "brush",
            "options": {
                "brush": {"size": 37, "opacity": 0.5},
                "foreground": [1, 0, 0],
                "toolOptions": {"brush_clear": true, "gradient_style": "radial"},
            },
        }),
    )
    .unwrap();
    app
}

#[test]
fn control_channel_switches_tool_before_applying_the_brush() {
    let mut app = eraser_with_brush_preset();
    let gradient_style = app.ui.tool_options.gradient_style.clone();
    app.session.journal.clear();
    let reply = execute(&mut app, "tool.presets.select", json!({"preset": "Brush Preset"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"]["tool"], "brush");
    assert_eq!(app.ui.tool, Tool::Brush, "the preset activates its tool");
    assert_eq!(app.session.tools.brush.size, 37.0);
    assert_eq!(app.session.tools.brush.opacity, 0.5);
    assert_eq!(app.session.tools.brush.hardness, 0.25, "the partial preset keeps the Brush tool's hardness");
    assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
    assert!(app.ui.tool_options.brush_clear);
    assert_eq!(app.ui.tool_options.gradient_style, gradient_style);
    assert_eq!(app.session.journal.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["tool.presets.select"]);
    choose_tool(&mut app, Tool::Eraser);
    assert_eq!(app.session.tools.brush.size, 13.0);
    assert_eq!(app.session.tools.brush.opacity, 0.8);
    assert_eq!(app.session.tools.brush.hardness, 0.75);
}

#[test]
fn the_panel_preserves_the_previous_tools_brush() {
    let mut app = eraser_with_brush_preset();
    select(&mut app, "Brush Preset");
    assert_eq!(app.ui.tool, Tool::Brush);
    assert_eq!(app.session.tools.brush.size, 37.0);
    choose_tool(&mut app, Tool::Eraser);
    assert_eq!(app.session.tools.brush.size, 13.0);
    assert_eq!(app.session.tools.brush.opacity, 0.8);
}

#[test]
fn action_playback_switches_to_the_presets_tool() {
    let mut app = eraser_with_brush_preset();
    let step = ActionStep::new("tool.presets.select", json!({"preset": "Brush Preset"}));
    app.session.actions_mut().list.push(Action::new("Apply Brush Preset", vec![step])).unwrap();
    app.run("actions.play", json!({"action": "Apply Brush Preset"})).unwrap();
    assert_eq!(app.ui.tool, Tool::Brush);
    assert_eq!(app.session.tools.brush.size, 37.0);
    choose_tool(&mut app, Tool::Eraser);
    assert_eq!(app.session.tools.brush.size, 13.0);
}

#[test]
fn control_channel_applies_legacy_crop_options_and_refits_the_frame() {
    let mut app = eraser_with_brush_preset();
    app.run("tool.presets.new", json!({"name": "Square", "tool": "crop", "options": {"toolOptions": {"crop_ratio": "1:1"}}})).unwrap();
    let reply = execute(&mut app, "tool.presets.select", json!({"preset": "Square"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(app.ui.tool, Tool::Crop);
    crate::canvas::testing::frame(&mut app);
    assert_eq!(crate::crop_ui::frame(&app).and_then(|frame| frame.crop_size()), Some((48.0, 48.0)));
    choose_tool(&mut app, Tool::Eraser);
    assert_eq!(app.session.tools.brush.size, 13.0);
}

#[test]
fn a_crop_preset_with_a_brush_keeps_the_erasers_brush() {
    let mut app = eraser_with_brush_preset();
    app.run(
        "tool.presets.new",
        json!({
            "name": "Square with Brush",
            "tool": "crop",
            "options": {"brush": {"size": 37, "opacity": 0.5}, "toolOptions": {"crop_ratio": "1:1"}, "foreground": [0, 1, 0]},
        }),
    )
    .unwrap();
    let original = (*app.session.tools.brush).clone();
    let tracked_revision = app.session.tools.brush.revision();
    let brush_revision = app.session.tools.brush_rev;

    let reply = execute(&mut app, "tool.presets.select", json!({"preset": "Square with Brush"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(app.ui.tool, Tool::Crop);
    assert_eq!(app.session.tools.foreground, [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(*app.session.tools.brush, original, "Crop must leave the Eraser's live brush alone");
    assert_eq!(app.session.tools.brush.revision(), tracked_revision);
    assert_eq!(app.session.tools.brush_rev, brush_revision);
    crate::canvas::testing::frame(&mut app);
    assert_eq!(crate::crop_ui::frame(&app).and_then(|frame| frame.crop_size()), Some((48.0, 48.0)));

    choose_tool(&mut app, Tool::Eraser);
    assert_eq!(*app.session.tools.brush, original);
}

#[test]
fn an_unknown_or_invalid_preset_preserves_tool_brushes_options_and_foreground() {
    let mut app = eraser_with_brush_preset();
    app.run("tool.presets.new", json!({"name": "Invalid", "tool": "brush", "options": {"brush": {"size": "invalid"}, "foreground": [1, 0, 0]}})).unwrap();
    app.run("tool.presets.new", json!({"name": "Invalid Color", "tool": "brush", "options": {"brush": {"size": 37}, "foreground": [1, "red", 0]}})).unwrap();
    let brush = (*app.session.tools.brush).clone();
    let brushes = app.ui.tool_brushes.clone();
    let options = serde_json::to_value(&app.ui.tool_options).unwrap();
    let foreground = app.session.tools.foreground;
    let revision = app.session.tools.brush_rev;
    let tracked_revision = app.session.tools.brush.revision();
    for name in ["Missing", "Invalid", "Invalid Color"] {
        let reply = execute(&mut app, "tool.presets.select", json!({"preset": name}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(app.ui.tool, Tool::Eraser);
        assert_eq!(app.ui.brush_tool, Tool::Eraser);
        assert_eq!(*app.session.tools.brush, brush);
        assert_eq!(app.ui.tool_brushes, brushes);
        assert_eq!(app.session.tools.foreground, foreground);
        assert_eq!(app.session.tools.brush_rev, revision);
        assert_eq!(app.session.tools.brush.revision(), tracked_revision);
        assert_eq!(serde_json::to_value(&app.ui.tool_options).unwrap(), options);
    }
}
