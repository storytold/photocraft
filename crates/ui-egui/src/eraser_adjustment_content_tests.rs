//! #17710: Levels content is an Eraser refusal, not an implicit edit of its mask.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::LayerPart;
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;
use std::sync::Arc;

use super::brush_refusal_alert_tests::{alerts, app, steps, stroke};
use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::control::{ControlRequest, Reply, handle};

const CONTENT_ALERT: &str = "The Eraser cannot edit this adjustment layer's content directly.";

fn levels(hidden: bool) -> Box<PhotocraftApp> {
    let mut app = app(Tool::Eraser);
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id.0, "name": "Lvl", "visible": !hidden})).unwrap();
    app.ui.tool_options.erase_to_history = false;
    app.sync_views();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

/// The exact selection event from a click on the panel's icon or mask thumbnail.
fn thumbnail(app: &mut PhotocraftApp, part: LayerPart) {
    let event = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![active(app)]), Some(part)));
    let ctx = app.ctx().clone();
    crate::panels::layers_events::apply_layers_events(app, &ctx, vec![event]);
}

fn mask(app: &PhotocraftApp) -> Vec<f32> {
    let surface = &app.session.active().unwrap().doc.layer(active(app)).unwrap().mask.as_ref().unwrap().surface;
    (0..64).flat_map(|y| (0..64).map(move |x| surface.sample_channel(x, y, 0))).collect()
}

/// OK on the open alert, so the next press can open its own.
fn dismiss(app: &mut PhotocraftApp) {
    let id = app.framework.dialogs.open_dialogs()[0].id;
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    assert!(alerts(app).is_empty());
}

fn call(app: &mut PhotocraftApp, method: &str, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let (request, _) = ControlRequest::new(method, params);
    match handle(app, &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method}: an immediate reply is required"),
    }
}

#[test]
fn a_levels_icon_targets_rgb_and_eraser_refuses_before_a_preview_or_commit() {
    for hidden in [true, false] {
        let mut app = levels(hidden);
        thumbnail(&mut app, LayerPart::Pixels);
        assert!(!app.ui.mask_target);
        assert_eq!(app.session.active().unwrap().channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Composite);
        assert!(crate::canvas::tabs::tab_title_at(&app, 0, 100.0).contains("(Lvl, RGB/8)"));
        let before = Arc::clone(&app.session.active().unwrap().doc);
        let before_mask = mask(&app);
        let history = steps(&app);
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
        assert_eq!(alerts(&app), [CONTENT_ALERT], "hidden={hidden}: content refusal wins at the press");
        assert!(app.live_stroke.is_none(), "the refused press starts no preview");
        tool_event(&mut app, ToolEvent::Move { x: 44.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: 44.0, y: 32.0 }, Modifiers::NONE);
        let inspected = call(&mut app, "ui.inspect", json!({}));
        let dialogs = inspected["result"]["dialogs"].as_array().unwrap();
        assert_eq!(dialogs.len(), 1);
        assert_eq!(dialogs[0]["fields"]["message"], CONTENT_ALERT);
        let id = dialogs[0]["id"].clone();
        assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": id}))["ok"], true);
        assert!(alerts(&app).is_empty(), "OK dismisses the alert");
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert_eq!(mask(&app), before_mask);
        assert_eq!(steps(&app), history);
    }
}

#[test]
fn clicking_a_shown_levels_mask_still_erases_it_in_one_history_step() {
    let mut app = levels(false);
    thumbnail(&mut app, LayerPart::Pixels);
    thumbnail(&mut app, LayerPart::LayerMask);
    assert!(app.ui.mask_target);
    assert!(crate::canvas::tabs::tab_title_at(&app, 0, 100.0).contains("(Lvl, Layer Mask/8)"));
    app.run("tools.setColors", json!({"background": "#000000"})).unwrap();
    let history = steps(&app);
    let before_mask = mask(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty());
    assert_ne!(mask(&app), before_mask);
    assert_eq!(steps(&app), history + 1);
    assert_eq!(app.session.active().unwrap().history.entries().last().map(String::as_str), Some("Eraser"));
}

#[test]
fn fill_and_paint_bucket_keep_the_adjustment_icon_mask_fallback() {
    for bucket in [false, true] {
        let mut app = levels(false);
        thumbnail(&mut app, LayerPart::Pixels);
        assert!(!app.ui.mask_target);
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
        let before = mask(&app);
        let history = steps(&app);
        if bucket {
            app.ui.tool = Tool::PaintBucket;
            app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
            tool_event(&mut app, ToolEvent::Down { x: 32.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
            tool_event(&mut app, ToolEvent::Up { x: 32.0, y: 32.0 }, Modifiers::NONE);
        } else {
            app.run("edit.fill", json!({"contents": "black"})).unwrap();
        }
        assert!(alerts(&app).is_empty(), "bucket={bucket}");
        assert_ne!(mask(&app), before, "bucket={bucket}: the mask is edited");
        assert_eq!(steps(&app), history + 1, "bucket={bucket}");
    }
}

#[test]
fn a_hidden_levels_mask_keeps_its_existing_hidden_target_refusal() {
    let mut app = levels(true);
    thumbnail(&mut app, LayerPart::LayerMask);
    let before = mask(&app);
    let history = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "this change does not add an Eraser hidden-mask alert");
    assert!(app.ui.status_error && app.ui.status.contains("target layer is hidden"));
    assert_eq!(mask(&app), before);
    assert_eq!(steps(&app), history);
}

#[test]
fn unmeasured_adjustment_kinds_and_missing_masks_get_no_new_eraser_content_alert() {
    let mut app = app(Tool::Eraser);
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({})).unwrap();
    thumbnail(&mut app, LayerPart::Pixels);
    assert!(alert(&app, Tool::Eraser, false).is_none());

    let mut app = levels(false);
    let id = active(&app);
    Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap().mask = None;
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(alert(&app, Tool::Eraser, false).is_none());
}

#[test]
fn composite_channel_aliases_clear_mask_ownership_before_the_content_refusal() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut app = levels(false);
    for (command, params) in [("channel.target.composite", json!({})), ("channel.target", json!({"channel": "composite"}))] {
        thumbnail(&mut app, LayerPart::LayerMask);
        app.run("channel.target", json!({"channel": "mask"})).unwrap();
        assert!(app.ui.mask_target, "a valid mask target retains ownership");
        assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::LayerMask);
        assert!(app.run("channel.target", json!({"channel": "not-a-channel"})).is_err());
        assert!(app.ui.mask_target, "a failed target command retains mask ownership");
        app.run(command, params).unwrap();
        assert!(!app.ui.mask_target, "{command}: composite targets the content");
        assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::Composite);
        let before = Arc::clone(&app.session.active().unwrap().doc);
        let before_mask = mask(&app);
        let history = steps(&app);
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
        assert_eq!(alerts(&app), [CONTENT_ALERT], "{command}");
        assert!(app.live_stroke.is_none());
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 32.0 }, Modifiers::NONE);
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert_eq!(mask(&app), before_mask);
        assert_eq!(steps(&app), history);
        dismiss(&mut app);
    }
}

#[test]
fn history_option_and_alt_keep_the_eraser_content_refusal_before_stroke_conversion() {
    let mut app = levels(false);
    thumbnail(&mut app, LayerPart::Pixels);
    for (history_option, alt) in [(true, false), (false, true), (true, true)] {
        app.ui.tool_options.erase_to_history = history_option;
        let before = Arc::clone(&app.session.active().unwrap().doc);
        let before_mask = mask(&app);
        let history = steps(&app);
        let mods = Modifiers { alt, ..Modifiers::NONE };
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, mods);
        assert_eq!(alerts(&app), [CONTENT_ALERT], "option={history_option}, alt={alt}");
        assert!(app.live_stroke.is_none(), "the content refusal precedes history-stroke conversion");
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 32.0 }, mods);
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert_eq!(mask(&app), before_mask);
        assert_eq!(steps(&app), history);
        dismiss(&mut app);
    }
}
