//! #12608: a Clone Stamp press that can't paint opens the reference application's alert with OK and paints nothing: a
//! hidden target layer, a layer with Lock All, several selected layers (#33264), and a group active with Sample:
//! Current Layer. A group with Sample: Current & Below or All Layers keeps today's alert, and the Brush keeps its own
//! group text.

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

/// #33264: the press cloned onto the active one of the selected layers without a word.
#[test]
fn several_selected_layers_until_one_is_selected() {
    let mut app = clone_stamp();
    let painted = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let empty = active(&app);
    app.run("layer.select", json!({"layers": [empty, painted]})).unwrap();
    app.sync_views();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the clone stamp tool because more than one layer is selected.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing cloned");

    app.run("layer.select", json!({"layer": painted})).unwrap();
    app.sync_views();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one selected layer clones");
}

#[test]
fn a_group_with_another_sample_setting_keeps_todays_alert() {
    let mut app = clone_stamp();
    app.run("layer.new.group", json!({})).unwrap();
    for sample in ["currentAndBelow", "all"] {
        app.ui.tool_options.clone_sample = sample.into();
        refused(&mut app, TODAY_GROUP);
    }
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
