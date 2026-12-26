//! #17787: Lock image pixels refuses the Color Replacement tool like Lock All, on the layer itself
//! or from a locked group or artboard around it: a press opens the "layer is locked" alert, paints
//! nothing and adds no History step; a drag opens one alert. Alt+click still samples the
//! foreground. Lock transparent pixels, Lock position and the artboard lock still paint; a hidden
//! layer and a group keep their own alerts first.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

const LOCKED: &str = "Could not use the Color Replacement tool because the layer is locked.";

/// A lock on the group or artboard around the active layer refuses the layer too.
#[test]
fn a_locked_group_or_artboard_around_the_layer() {
    for wrap in ["layer.groupLayers", "layer.new.artboardFromLayers"] {
        let mut app = app(Tool::ColorReplacement);
        let child = active(&app);
        app.run(wrap, json!({})).unwrap();
        let container = active(&app);
        assert_ne!(container, child, "{wrap}: the new container is active");
        for locks in [json!({"pixels": true}), json!({"pixels": false, "all": true})] {
            app.run("layer.select", json!({"layer": container})).unwrap();
            app.run("layer.lockLayers", locks).unwrap();
            app.run("layer.select", json!({"layer": child})).unwrap();
            refused(&mut app, LOCKED);
        }
    }
}

#[test]
fn alt_click_on_a_locked_layer_samples_the_foreground() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    let before = steps(&app);
    tool_event(&mut app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::ALT);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_eq!(steps(&app), before, "no History step");
    let fg = app.session.tools.foreground;
    assert!(fg[0] > 0.8 && fg[1] < 0.2, "the foreground took the layer's red: {fg:?}");
}
