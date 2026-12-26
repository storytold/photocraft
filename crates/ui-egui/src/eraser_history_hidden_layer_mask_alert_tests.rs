//! #28522: Erase to History on the mask of a hidden pixel layer says in an alert why nothing was painted.

use std::sync::Arc;

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, stroke};
use super::*;

/// The Eraser with Erase to History on, on the active layer's mask, and that layer hidden.
fn hidden_mask(app: &mut PhotocraftApp) {
    app.run("channel.target.layerMask", json!({})).unwrap();
    app.run("layer.setProps", json!({"visible": false})).unwrap();
    app.ui.tool_options.erase_to_history = true;
    app.sync_views();
    assert_eq!(crate::canvas::paint_target(app), json!("mask"));
}

fn status_bar_only(app: &mut PhotocraftApp, case: &str) {
    app.ui.status_error = false;
    stroke(app);
    assert!(alerts(app).is_empty() && app.ui.status_error, "{case}: {:?}", alerts(app));
}

#[test]
fn erase_to_history_on_a_hidden_layers_mask_alerts_and_paints_nothing() {
    let mut app = app(Tool::Eraser);
    app.background_jobs = false;
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    // Erase to History is greyed while its source lacks the mask (#28521).
    let row = app.session.active().unwrap().history.past_len();
    app.run("history.setSource", json!({"state": row})).unwrap();
    hidden_mask(&mut app);
    let doc = Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the eraser because the target layer is hidden.");
    assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing painted");
    assert!(app.ui.tool_options.erase_to_history && crate::eraser_ui::history_available(&app), "the option stays on and enabled");

    // Not measured, so these keep the status bar: a plain erase, and an adjustment layer's mask.
    app.ui.tool_options.erase_to_history = false;
    status_bar_only(&mut app, "plain erase");
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    hidden_mask(&mut app);
    status_bar_only(&mut app, "adjustment layer");
}
