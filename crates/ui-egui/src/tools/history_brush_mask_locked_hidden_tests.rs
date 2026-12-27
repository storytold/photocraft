//! #28462: with a pixel layer's mask targeted, a History Brush press on a locked or hidden layer opens the same alert as
//! on the layer's pixels, checked before the source, and `paint.historyBrush` returns the same text.

use egui::Modifiers;
use photocraft_engine::hidden_target::HISTORY_BRUSH_HIDDEN;
use photocraft_engine::retouch_cmds::{HISTORY_BRUSH_CANVAS_SIZE, HISTORY_BRUSH_LOCKED, HISTORY_BRUSH_MISSING_LAYER};
use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, steps};
use super::*;
use crate::canvas::{ToolEvent, tool_event};

/// The active layer's mask is targeted and black; the source state has it white, so a stroke would show.
fn masked() -> Box<PhotocraftApp> {
    let mut app = app(Tool::HistoryBrush);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let source = steps(&app);
    app.run("edit.fill", json!({"contents": "black", "target": "mask"})).unwrap();
    app.run("history.setSource", json!({"state": source})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.sync_views();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    app
}

fn lock_all(app: &mut PhotocraftApp) {
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
}

fn hide(app: &mut PhotocraftApp) {
    let id = active(app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
}

/// Puts the active layer in a group with Lock All and makes it active again, its mask targeted.
fn lock_the_group(app: &mut PhotocraftApp) {
    let id = active(app);
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = active(app);
    assert_ne!(group, id, "the group is active");
    app.run("layer.setProps", json!({"layer": group, "locked": true})).unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.sync_views();
    assert_eq!((active(app), crate::canvas::paint_target(app)), (id, json!("mask")));
}

fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 24.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 24.0, y: 32.0 }, Modifiers::NONE);
}

fn command(app: &mut PhotocraftApp) -> Result<(), String> {
    let params = json!({"points": [[24, 32]], "size": 21, "target": "mask"});
    app.session.execute("paint.historyBrush", params).map(|_| ()).map_err(|e| e.to_string())
}

fn layer(app: &PhotocraftApp) -> photocraft_doc::Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
}

fn mask_at_click(app: &PhotocraftApp) -> f32 {
    layer(app).mask.unwrap().surface.sample_channel(24, 32, 0)
}

/// The press opens `expected` alone and the release adds none; the command returns the same text; nothing is edited.
fn assert_refused(app: &mut PhotocraftApp, expected: &str, case: &str) {
    let (history, before) = (steps(app), layer(app));
    tool_event(app, ToolEvent::Down { x: 24.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    assert_eq!(alerts(app), [expected], "{case}: at the press");
    tool_event(app, ToolEvent::Up { x: 24.0, y: 32.0 }, Modifiers::NONE);
    assert_eq!(alerts(app), [expected], "{case}: no second alert");
    assert!(!app.ui.status_error, "{case}: no status-bar error: {:?}", app.ui.status);
    let id = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    assert!(alerts(app).is_empty(), "{case}: OK closes it");
    assert_eq!(command(app).unwrap_err(), expected, "{case}: the command");
    assert_eq!(steps(app), history, "{case}: no History state");
    let after = layer(app);
    assert_eq!(after.mask.as_ref().unwrap().surface, before.mask.as_ref().unwrap().surface, "{case}: the mask");
    assert_eq!(after.surface(), before.surface(), "{case}: the pixels");
}

#[test]
fn a_locked_or_hidden_layer_opens_its_alert_before_the_source_is_checked() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup, &str); 5] = [
        ("Lock All", lock_all, HISTORY_BRUSH_LOCKED),
        ("a group with Lock All", lock_the_group, HISTORY_BRUSH_LOCKED),
        ("hidden", hide, HISTORY_BRUSH_HIDDEN),
        (
            "hidden and Lock All",
            |app| {
                hide(app);
                lock_all(app);
            },
            HISTORY_BRUSH_HIDDEN,
        ),
        (
            "Lock All, the source lacks the layer",
            |app| {
                app.run("history.setSource", json!({"state": 0})).unwrap();
                lock_all(app);
            },
            HISTORY_BRUSH_LOCKED,
        ),
    ];
    for (case, setup, expected) in cases {
        let mut app = masked();
        setup(&mut app);
        assert_refused(&mut app, expected, case);
    }
}

#[test]
fn a_shown_unlocked_layer_keeps_the_missing_layer_alert() {
    let mut app = masked();
    app.run("history.setSource", json!({"state": 0})).unwrap();
    click(&mut app);
    assert_eq!(alerts(&app), [HISTORY_BRUSH_MISSING_LAYER]);
}

#[test]
fn the_other_locks_let_the_mask_be_painted() {
    for locks in [
        json!({"pixels": true}),
        json!({"transparency": true}),
        json!({"position": true}),
        json!({"artboard": true}),
        json!({"pixels": true, "transparency": true, "position": true}),
    ] {
        let mut app = masked();
        app.run("layer.lockLayers", locks.clone()).unwrap();
        let (history, before) = (steps(&app), mask_at_click(&app));
        click(&mut app);
        assert!(alerts(&app).is_empty(), "{locks}: {:?}", alerts(&app));
        assert!(mask_at_click(&app) > before, "{locks}: the source's white mask shows at the click");
        assert_eq!(steps(&app), history + 1, "{locks}");
    }
}

/// On the layer's pixels the source is still checked before the lock.
#[test]
fn a_pixels_target_still_checks_the_source_before_the_lock() {
    let mut app = app(Tool::HistoryBrush);
    lock_all(&mut app);
    app.run("image.canvasSize", json!({"width": 80, "height": 64, "anchor": "topLeft"})).unwrap();
    click(&mut app);
    assert_eq!(alerts(&app), [HISTORY_BRUSH_CANVAS_SIZE]);
}

/// Cases the measurement leaves out keep the status bar and the shared texts.
#[test]
fn a_disabled_mask_and_an_adjustment_layers_mask_keep_the_status_bar() {
    type Setup = fn(&mut PhotocraftApp);
    let disabled: Setup = |app| {
        let id = active(app);
        app.run("layer.layerMask.enabled", json!({"layer": id, "enabled": false})).unwrap();
    };
    let adjustment: Setup = |app| {
        app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
        app.run("channel.target.layerMask", json!({})).unwrap();
    };
    for (case, setup) in [("disabled", disabled), ("adjustment", adjustment)] {
        for refuse in [lock_all as Setup, hide] {
            let mut app = masked();
            setup(&mut app);
            let state = steps(&app);
            app.run("history.setSource", json!({"state": state})).unwrap();
            refuse(&mut app);
            app.sync_views();
            assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "{case}");
            let history = steps(&app);
            click(&mut app);
            assert!(alerts(&app).is_empty(), "{case}: {:?}", alerts(&app));
            assert!(app.ui.status_error, "{case}: {:?}", app.ui.status);
            assert_eq!(steps(&app), history, "{case}");
            let error = command(&mut app).unwrap_err();
            assert!(![HISTORY_BRUSH_LOCKED, HISTORY_BRUSH_HIDDEN].contains(&error.as_str()), "{case}: {error}");
        }
    }
}
