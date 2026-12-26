//! #27160: a press with the Color Replacement tool in an Indexed Color, Bitmap, Grayscale or RGB 32-bit document
//! opens the reference application's alert with OK, once, and paints nothing. The hidden, locked and group alerts and
//! Alt+click sampling stay as they are there.

use egui::Modifiers;
use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::control::{ControlRequest, Reply, handle};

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

/// Each refused kind of document with its alert.
fn refused_documents() -> [(Box<PhotocraftApp>, &'static str); 5] {
    [
        (converted(&["image.mode.indexedColor"]), INDEXED),
        (converted(&["image.mode.grayscale", "image.mode.bitmap"]), NOT_FULL_COLOR),
        (converted(&["image.mode.grayscale"]), NOT_FULL_COLOR),
        (converted(&["image.mode.grayscale", "image.mode.bits16"]), NOT_FULL_COLOR),
        (converted(&["image.mode.bits32"]), DEPTH_32),
    ]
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

#[test]
fn the_alert_is_listed_and_confirmed_over_the_control_channel() {
    let ctx = egui::Context::default();
    let mut app = converted(&["image.mode.indexedColor"]);
    stroke(&mut app);
    let mut call = |method: &str, params: serde_json::Value| {
        let (req, _rx) = ControlRequest::new(method, params);
        match handle(&mut app, &ctx, &req) {
            Reply::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    let inspect = call("ui.inspect", json!({}));
    let dialog = &inspect["result"]["dialogs"][0];
    assert_eq!(dialog["fields"]["message"], INDEXED, "{inspect}");
    assert_eq!(call("ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true);
    assert!(alerts(&app).is_empty());
}

/// Which alert wins on such a layer in a refused mode wasn't measured: the layer's own stays.
#[test]
fn hidden_locked_and_group_layers_keep_their_alerts() {
    for mode in ["image.mode.grayscale", "image.mode.bits32"] {
        let mut hidden = converted(&[mode]);
        let id = active(&hidden);
        hidden.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
        refused(&mut hidden, "Could not use the Color Replacement tool because the target layer is hidden.");

        let mut locked = converted(&[mode]);
        locked.run("layer.lockLayers", json!({"all": true})).unwrap();
        refused(&mut locked, "Could not use the Color Replacement tool because the layer is locked.");

        let mut group = converted(&[mode]);
        group.run("layer.new.group", json!({})).unwrap();
        refused(&mut group, "Could not use the Color Replacement tool because the target is a group.");
    }
}

#[test]
fn alt_click_still_samples() {
    for (mut app, want) in refused_documents() {
        app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
        let before = app.session.tools.foreground;
        tool_event(&mut app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::ALT);
        tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 30.0 }, Modifiers::ALT);
        assert!(alerts(&app).is_empty(), "{want}: no alert");
        assert_ne!(app.session.tools.foreground, before, "{want}: the colour was sampled");
    }
}

#[test]
fn full_colour_documents_keep_painting() {
    for commands in [&[][..], &["image.mode.bits16"], &["image.mode.cmyk"], &["image.mode.lab"]] {
        let mut app = converted(commands);
        let before = steps(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "{commands:?}: {:?}", alerts(&app));
        assert_eq!(steps(&app), before + 1, "{commands:?}: the stroke was applied");
    }
}
