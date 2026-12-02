//! #18076 through the Perspective Crop canvas and the menu control channel.

use std::collections::BTreeMap;

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::control::{ControlRequest, Reply};
use crate::perspective_crop_ui;
use crate::state::Tool;

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        Reply::Done(reply) if reply["ok"] == true => Ok(reply["result"].clone()),
        Reply::Done(reply) => Err(reply["error"].as_str().unwrap_or_default().to_owned()),
        _ => panic!("expected an immediate reply to {method}"),
    }
}

fn states(app: &mut PhotocraftApp) -> BTreeMap<String, bool> {
    control(app, "ui.menu.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| Some((row["id"].as_str()?.to_owned(), row["enabled"].as_bool()?)))
        .collect()
}

fn pointer(app: &mut PhotocraftApp, event: ToolEvent) {
    tool_event(app, event, Modifiers::NONE);
}

#[test]
fn a_complete_quad_gates_file_and_window_actions_until_cleared() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    for name in ["First", "Second"] {
        app.run("file.new", json!({"name": name, "width": 200, "height": 150})).unwrap();
    }
    app.sync_views();
    app.session.set_active(0);
    app.ui.tool = Tool::PerspectiveCrop;
    *app.ui.recent_files = vec!["recent.png".into()];

    let idle = states(&mut app);
    let blocked = [
        "file.new",
        "file.open",
        "file.openRecent.0",
        "file.clearRecent",
        "file.closeAll",
        "file.closeOthers",
        "file.fileInfo",
        "window.document.1",
        "window.arrange.twoUpVertical",
        "window.workspace.essentials",
        "window.panel.adjustments",
        "window.panel.contextualTaskBar",
    ];
    for id in blocked {
        assert!(idle[id], "{id} starts enabled");
    }

    pointer(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 });
    pointer(&mut app, ToolEvent::Up { x: 20.0, y: 20.0 });
    assert!(perspective_crop_ui::pending(&app) && perspective_crop_ui::quad(&app).is_none());
    assert_eq!(states(&mut app), idle, "one corner leaves the menus alone");
    perspective_crop_ui::cancel(&mut app);

    pointer(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 });
    pointer(&mut app, ToolEvent::Move { x: 120.0, y: 90.0, pressure: 1.0 });
    pointer(&mut app, ToolEvent::Up { x: 120.0, y: 90.0 });
    assert!(perspective_crop_ui::quad(&app).is_some());

    let drawing = states(&mut app);
    for id in blocked {
        assert!(!drawing[id], "{id} is disabled with a completed quad");
    }
    for id in ["file.close", "file.save", "file.saveAs", "file.saveACopy", "file.exit", "window.document.0", "view.zoomIn", "edit.copy"] {
        assert_eq!(drawing[id], idle[id], "{id} keeps its ordinary availability");
    }
    assert!(control(&mut app, "ui.menu.invoke", json!({"id": "window.document.1"})).is_err());
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "window.document.1", json!({})).is_err());
    assert_eq!(app.session.active_index(), Some(0));
    assert!(perspective_crop_ui::quad(&app).is_some());

    perspective_crop_ui::cancel(&mut app);
    assert_eq!(states(&mut app), idle);
    control(&mut app, "ui.menu.invoke", json!({"id": "window.document.1"})).unwrap();
    assert_eq!(app.session.active_index(), Some(1));
}
