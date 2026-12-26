//! #11978: the Perspective Crop options bar shows its Cancel and Commit buttons only during a
//! session (a quad, or corners being clicked).

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

#[test]
fn commit_and_cancel_show_only_while_something_is_pending() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    assert!(!commit_shown(&app), "nothing pending");

    // A box drag in progress, then the quad it drew.
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 120.0, y: 90.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(commit_shown(&app), "a drag");
    tool_event(&mut app, ToolEvent::Up { x: 120.0, y: 90.0 }, Modifiers::NONE);
    assert!(quad(&app).is_some() && commit_shown(&app), "the quad it drew");
    cancel(&mut app);
    assert!(!commit_shown(&app), "gone after cancel");

    // Clicked corners.
    tool_event(&mut app, ToolEvent::Down { x: 60.0, y: 50.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 60.0, y: 50.0 }, Modifiers::NONE);
    assert!(quad(&app).is_none() && commit_shown(&app), "clicked corners");
}
