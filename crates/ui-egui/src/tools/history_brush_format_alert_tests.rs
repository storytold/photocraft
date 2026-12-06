//! #18026: when the History Brush refuses a source state of another colour mode (RGB to Grayscale,
//! any other mode in an Indexed Color or Bitmap document) or another bit depth, a stroke opens the
//! reference application's alert with OK, once, adds no History state and paints nothing, and the
//! status bar shows no error as well. Its other refusals keep the status bar.

use serde_json::json;

use super::brush_refusal_alert_tests::{alerts, app, refused, steps, stroke};
use super::*;

const MODE: &str = "Could not use the history brush because the current color mode does not match that of the history state.";
const DEPTH: &str = "Could not use the history brush because the current bit depth does not match that of the history state.";

/// The fixture's document with the History Brush, its source the Fill state (row 2), then `convert`.
fn converted(convert: &[(&str, serde_json::Value)]) -> Box<PhotocraftApp> {
    let mut app = app(Tool::HistoryBrush);
    app.run("history.setSource", json!({"state": 2})).unwrap();
    for (id, p) in convert {
        app.run(id, p.clone()).unwrap();
    }
    app
}

fn refused_without_status(app: &mut PhotocraftApp, want: &str) {
    refused(app, want);
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
}

#[test]
fn rgb_to_grayscale() {
    let mut app = converted(&[("image.mode.grayscale", json!({}))]);
    refused_without_status(&mut app, MODE);
}

#[test]
fn an_indexed_color_document() {
    let mut app = converted(&[("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"}))]);
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Indexed);
    refused_without_status(&mut app, MODE);
}

#[test]
fn a_bitmap_document() {
    let mut app = converted(&[("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({}))]);
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Bitmap);
    refused_without_status(&mut app, MODE);
}

#[test]
fn another_bit_depth() {
    let mut app = converted(&[("image.mode.bits16", json!({}))]);
    refused_without_status(&mut app, DEPTH);
}

/// A source of the document's own mode and depth still paints, with no alert.
#[test]
fn a_source_of_the_same_format_paints() {
    let mut app = converted(&[]);
    app.run("edit.fill", json!({"color": "#1e1edc"})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1);
}

/// As with the Art History Brush (#12638), the alert was measured on a layer's pixels only: with
/// the layer mask targeted the refusal keeps the status bar.
#[test]
fn a_mask_target_keeps_the_status_bar() {
    let mut app = converted(&[("layer.layerMask.revealAll", json!({}))]);
    app.run("history.setSource", json!({"state": steps(&app)})).unwrap();
    app.run("image.mode.bits16", json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before);
    assert!(app.ui.status_error && app.ui.status == DEPTH, "{:?}", app.ui.status);
}
