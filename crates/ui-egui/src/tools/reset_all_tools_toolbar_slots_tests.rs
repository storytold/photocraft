//! #18193: Reset All Tools puts every toolbar group slot back to its default tool.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": id, "params": params}));
    handle(app, &ctx, &req);
    app.sync_views();
}

fn answer_dialog(app: &mut PhotocraftApp, method: &str, dialog: &str) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new(method, json!({"dialog": dialog}));
    let out = match handle(app, &ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    };
    app.sync_views();
    out
}

#[test]
fn reset_all_tools_clears_toolbar_slot_memory() {
    let mut app = app();
    app.ui.tool = Tool::PaintBucket;
    app.ui.remember_group_tool(Tool::PaintBucket);
    app.ui.tool = Tool::Zoom;
    app.ui.remember_group_tool(Tool::Zoom);
    assert!(app.ui.group_tools.contains(&Tool::PaintBucket), "Paint Bucket was remembered for its slot");

    invoke(&mut app, "tool.resetAll", json!({"confirmed": true}));

    assert!(!app.ui.group_tools.contains(&Tool::PaintBucket), "the Paint Bucket slot goes back to Gradient");
    assert_eq!(app.ui.tool, Tool::Zoom, "the current tool stays current");
}

#[test]
fn reset_all_tools_cancel_and_reset_tool_leave_slots_alone() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.ui.tool = Tool::PaintBucket;
    app.ui.remember_group_tool(Tool::PaintBucket);
    app.ui.tool = Tool::Zoom;
    app.ui.remember_group_tool(Tool::Zoom);
    let before = app.ui.group_tools.clone();

    let dialog = crate::menus::invoke(&mut app, &ctx, "tool.resetAll", json!({})).unwrap()["dialog"].as_str().unwrap().to_string();
    assert_eq!(answer_dialog(&mut app, "ui.dialog.cancel", &dialog)["ok"], true);
    assert_eq!(app.ui.group_tools, before, "Cancel changes no slot");

    app.ui.tool = Tool::Brush;
    invoke(&mut app, "tool.reset", json!({}));
    assert_eq!(app.ui.group_tools, before, "Reset Tool does not change any slot");
}

#[test]
fn reset_all_tools_keeps_toolbar_customization() {
    let mut app = app();
    let custom = app.session.prefs().toolbar.clone();
    app.ui.remember_group_tool(Tool::PaintBucket);
    invoke(&mut app, "tool.resetAll", json!({"confirmed": true}));
    assert_eq!(app.session.prefs().toolbar, custom, "a custom toolbar layout stays as it is");
}
