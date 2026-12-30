//! #27160: a press with the Color Replacement tool in an Indexed Color, Bitmap, Grayscale or RGB 32-bit document
//! opens the reference application's alert with OK, once, and paints nothing. The hidden, locked and group alerts and
//! Alt+click sampling stay as they are there.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

const INDEXED: &str = "Could not use the Color Replacement tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";
const NOT_FULL_COLOR: &str = "Could not use the Color Replacement tool because it only works in full color modes.";
const DEPTH_32: &str =
    "Could not use the Color Replacement tool because it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).";

/// The fixture's document after the mode `commands`.
fn converted(commands: &[&str]) -> Box<PhotocraftApp> {
    let mut app = app(Tool::ColorReplacement);
    for id in commands {
        let params = if *id == "image.mode.indexedColor" { json!({"palette": "exact", "dither": "none", "forced": "none"}) } else { json!({}) };
        app.run(id, params).unwrap();
    }
    app.sync_views();
    app
}

/// A refused document for each alert; the engine's own tests hold every mode and depth.
fn refused_documents() -> [(Box<PhotocraftApp>, &'static str); 3] {
    [(converted(&["image.mode.indexedColor"]), INDEXED), (converted(&["image.mode.grayscale"]), NOT_FULL_COLOR), (converted(&["image.mode.bits32"]), DEPTH_32)]
}

#[test]
fn a_press_opens_the_command_s_message_and_paints_nothing() {
    for (mut app, want) in refused_documents() {
        let before = app.session.active().unwrap().doc.clone();
        refused(&mut app, want);
        assert!(!app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
        assert!(app.session.active().unwrap().doc.layers == before.layers, "{want}: pixels unchanged");
        let err = app.session.execute("paint.colorReplacement", json!({"points": [[20, 32], [44, 32]]})).unwrap_err().to_string();
        assert_eq!(err, want, "the command says the same");
    }
}

/// Which alert wins on such a layer in a refused mode wasn't measured: the layer's own stays.
#[test]
fn hidden_locked_and_group_layers_keep_their_alerts() {
    let mut app = converted(&["image.mode.bits32"]);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target layer is hidden.");
    app.run("layer.setProps", json!({"layer": id, "visible": true})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the layer is locked.");
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target is a group.");
}

#[test]
fn alt_click_still_samples() {
    let mut app = converted(&["image.mode.indexedColor"]);
    app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    let before = app.session.tools.foreground;
    tool_event(&mut app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::ALT);
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
    assert_ne!(app.session.tools.foreground, before, "the colour was sampled");
}
