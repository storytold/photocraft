//! #28506: an Eraser press on a hidden pixel layer, a pixel layer with Lock All or a group opens the Brush's alert with
//! the eraser as the tool, and erases nothing. The unmeasured cases keep today's messages.

use std::sync::Arc;

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;

const HIDDEN_LAYER: &str = "Could not use the eraser because the target layer is hidden.";
const LOCKED_LAYER: &str = "Could not use the eraser because the layer is locked.";
const GROUP_PIXELS: &str = "Could not use the eraser because the pixels in a group cannot be edited without merging the group.";

const HIDE: (&str, &str) = ("layer.setProps", "visible");
const LOCK_ALL: (&str, &str) = ("layer.lockLayers", "all");

/// [`app`] with the Eraser, converted by `modes` in turn.
fn eraser(modes: &[(&str, serde_json::Value)]) -> Box<PhotocraftApp> {
    let mut app = app(Tool::Eraser);
    app.background_jobs = false;
    for (command, params) in modes {
        app.run(command, params.clone()).unwrap();
    }
    app.sync_views();
    app
}

fn set(app: &mut PhotocraftApp, (command, key): (&str, &str), value: bool) {
    app.run(command, json!({(key): value})).unwrap();
}

/// The press opens `want` once and leaves the document as it was.
fn refused_unchanged(app: &mut PhotocraftApp, want: &str) {
    let doc = Arc::clone(&app.session.active().unwrap().doc);
    refused(app, want);
    assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing erased");
    assert!(!app.ui.status_error, "no status bar error as well: {}", app.ui.status);
}

/// The press is refused in the status bar, as before.
fn status_bar_only(app: &mut PhotocraftApp, case: &str) {
    let before = steps(app);
    app.ui.status.clear();
    stroke(app);
    assert!(alerts(app).is_empty(), "{case}: {:?}", alerts(app));
    assert!(app.ui.status_error, "{case}: {}", app.ui.status);
    assert_eq!(steps(app), before, "{case}");
}

fn erases(app: &mut PhotocraftApp, case: &str) {
    let before = steps(app);
    stroke(app);
    assert!(alerts(app).is_empty(), "{case}: {:?}", alerts(app));
    assert_eq!(steps(app), before + 1, "{case}: one Eraser state");
}

#[test]
fn hidden_locked_and_group_alert_in_every_measured_colour_mode() {
    let modes = [
        ("RGB", vec![]),
        (
            "Duotone",
            vec![
                ("image.mode.grayscale", json!({})),
                ("image.mode.duotone", json!({"type": "duotone", "inks": [{"name": "Black"}, {"name": "Orange", "color": "#ff8000"}]})),
            ],
        ),
        ("CMYK", vec![("image.mode.cmyk", json!({}))]),
        ("Lab", vec![("image.mode.lab", json!({}))]),
    ];
    for (name, commands) in modes {
        let mut app = eraser(&commands);
        for mode in ["brush", "pencil", "block"] {
            eprintln!("{name}, {mode}");
            app.ui.tool_options.eraser_mode = mode.into();
            set(&mut app, HIDE, false);
            refused_unchanged(&mut app, HIDDEN_LAYER);
            // Hidden comes before the lock, as for the Brush.
            set(&mut app, LOCK_ALL, true);
            refused_unchanged(&mut app, HIDDEN_LAYER);
            set(&mut app, HIDE, true);
            refused_unchanged(&mut app, LOCKED_LAYER);
            set(&mut app, LOCK_ALL, false);
            erases(&mut app, name);
        }
        app.run("layer.groupLayers", json!({})).unwrap();
        app.sync_views();
        refused_unchanged(&mut app, GROUP_PIXELS);
    }
}

#[test]
fn a_groups_targeted_mask_still_erases() {
    let mut app = eraser(&[]);
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("tools.setColors", json!({"background": "#000000"})).unwrap();
    app.sync_views();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    erases(&mut app, "group mask");
}

/// #28515: the press check knows the plain Eraser, also with the target only the Layers panel holds, and Erase to
/// History (the option, or Alt for one stroke) keeps the hidden refusal.
#[test]
fn a_filter_mask_in_a_hidden_group_erases_but_not_to_history() {
    let mut app = eraser(&[]);
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    // Erase to History is greyed while its source lacks the filter mask (#28514).
    let row = app.session.active().unwrap().history.past_len();
    app.run("history.setSource", json!({"state": row})).unwrap();
    let smart = active(&app);
    app.run("layer.groupLayers", json!({})).unwrap();
    set(&mut app, HIDE, false);
    app.run("layer.select", json!({"layer": smart})).unwrap();
    app.sync_views();
    app.select_filter_mask_target(Some(smart));
    assert_eq!(crate::canvas::paint_target(&app), json!("filterMask"));
    erases(&mut app, "filter mask");

    app.ui.tool_options.erase_to_history = true;
    status_bar_only(&mut app, "Erase to History");
    app.ui.tool_options.erase_to_history = false;
    let before = steps(&app);
    app.ui.status_error = false;
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, egui::Modifiers::ALT);
    assert!(app.ui.status_error, "refused at the press");
    crate::canvas::tool_event(&mut app, crate::canvas::ToolEvent::Up { x: 20.0, y: 32.0 }, egui::Modifiers::ALT);
    assert_eq!(steps(&app), before);
}

#[test]
fn unmeasured_locks_and_hidden_targets_keep_the_status_bar() {
    let mut pixels = eraser(&[]);
    set(&mut pixels, ("layer.lockLayers", "pixels"), true);
    status_bar_only(&mut pixels, "Lock Image Pixels alone");

    // The layer's own eye and lock are free; only the group around it is hidden or locked.
    for (case, state, value) in [("hidden group", HIDE, false), ("locked group", LOCK_ALL, true)] {
        let mut app = eraser(&[]);
        let child = active(&app);
        app.run("layer.groupLayers", json!({})).unwrap();
        set(&mut app, state, value);
        app.run("layer.select", json!({"layer": child})).unwrap();
        app.sync_views();
        assert_eq!(active(&app), child);
        status_bar_only(&mut app, case);
    }

    let mut mask = eraser(&[]);
    mask.run("layer.layerMask.revealAll", json!({})).unwrap();
    mask.run("channel.target.layerMask", json!({})).unwrap();
    set(&mut mask, HIDE, false);
    status_bar_only(&mut mask, "a hidden layer's mask");
}
