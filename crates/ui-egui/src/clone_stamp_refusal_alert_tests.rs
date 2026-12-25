//! #12608: a Clone Stamp press that can't paint opens the reference application's alert with OK and paints nothing: a
//! hidden target layer, a layer with Lock All, and a group active with Sample: Current Layer. A group with Sample:
//! Current & Below or All Layers keeps today's alert, and the Brush keeps its own group text.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::tools::brush_refusal::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};

const HIDDEN: &str = "Could not use the clone stamp tool because the target layer is hidden.";
const GROUP: &str = "Could not use the clone stamp tool because the source is a group.";
/// Today's group alert (`refuse_group`), kept where the reference was not measured.
const TODAY_GROUP: &str = "Could not use the Clone Stamp Tool because the target layer is a group.";

/// An Alt-click: the clone source.
fn set_source(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::ALT);
}

/// The Clone Stamp on the painted layer, with a source set.
fn clone_stamp() -> Box<PhotocraftApp> {
    let mut app = app(Tool::CloneStamp);
    set_source(&mut app, 50.0, 32.0);
    app
}

#[test]
fn a_hidden_target_layer() {
    let mut app = clone_stamp();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, HIDDEN);
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn a_group_with_sample_current_layer() {
    let mut app = clone_stamp();
    assert_eq!(app.ui.tool_options.clone_sample, "current", "the default Sample");
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, GROUP);
}

#[test]
fn a_group_with_another_sample_setting_keeps_todays_alert() {
    let mut app = clone_stamp();
    app.run("layer.new.group", json!({})).unwrap();
    app.ui.tool_options.clone_sample = "currentAndBelow".into();
    let before = steps(&app);
    stroke(&mut app);
    assert_eq!(alerts(&app), [TODAY_GROUP]);
    assert_eq!(steps(&app), before, "no History step");
}

#[test]
fn an_alt_click_on_a_hidden_or_locked_layer_only_sets_the_source() {
    let mut app = app(Tool::CloneStamp);
    let id = active(&app);
    for lock in [true, false] {
        app.run("layer.setProps", json!({"layer": id, "visible": lock, "locks": {"all": lock}})).unwrap();
        let before = steps(&app);
        app.ui.clone_source = None;
        set_source(&mut app, 50.0, 32.0);
        assert_eq!(app.ui.clone_source, Some([50.0, 32.0]), "lock {lock}: the source is set");
        assert!(alerts(&app).is_empty(), "lock {lock}: {:?}", alerts(&app));
        assert_eq!(steps(&app), before, "lock {lock}: no history step");
    }
}
