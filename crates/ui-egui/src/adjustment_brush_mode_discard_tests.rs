//! #28451: a mode change that discards the active adjustment layer leaves no layer active, and the
//! Adjustment Brush keeps its kind instead of painting into the layer below.

use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const KIND: &str = "colorVibrance";

/// Color and vibrance, active, over the adjustment layer `below`, with the Adjustment Brush set to
/// that kind.
fn app(below: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 160, "background": "white"})).unwrap();
    app.run(&format!("layer.newAdjustmentLayer.{below}"), json!({})).unwrap();
    app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    app.ui.tool = Tool::AdjustmentBrush;
    app.ui.tool_options.adjustment_brush_kind = KIND.into();
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    app
}

fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 80.0, y: 80.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 80.0, y: 80.0 }, Modifiers::NONE);
    app.sync_views();
}

/// The layers from the bottom, the active one, the selected ones and the History length.
fn state(app: &PhotocraftApp) -> (Vec<String>, Option<photocraft_doc::LayerId>, usize, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.iter().map(|l| l.name.clone()).collect(), st.active_layer, st.selected_layers().len(), st.history.past_len())
}

#[test]
fn the_discarded_active_layer_leaves_nothing_active() {
    for command in ["image.mode.grayscale", "image.mode.cmyk", "image.mode.lab"] {
        // Every mode keeps Invert.
        let mut app = app("invert");
        let before = state(&app);
        app.run(command, json!({})).unwrap();
        app.sync_views();
        let after = state(&app);
        assert_eq!(after.0, before.0[..2], "{command}: only the discarded layer goes");
        assert_eq!((after.1, after.2), (None, 0), "{command}: nothing is active or selected");
        assert_eq!(app.ui.tool_options.adjustment_brush_kind, KIND, "{command}: the brush keeps its kind");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(state(&app).0, before.0);
        assert_eq!((state(&app).1, state(&app).2), (before.1, 1), "{command}: Undo brings it back active and selected");
    }
}

/// 32 Bits/Channel still merges a visible layer into the ones below it (#28452). A hidden one is discarded.
#[test]
fn a_hidden_layer_discarded_by_32_bits_leaves_nothing_active() {
    let mut app = app("levels");
    app.run("layer.setProps", json!({"visible": false})).unwrap();
    let before = state(&app);
    app.run("image.mode.bits32", json!({})).unwrap();
    let after = state(&app);
    assert_eq!((&after.0[..], after.1, after.2), (&before.0[..2], None, 0));
}

/// Back in RGB, with still no layer selected, a click makes a new layer of the brush's kind on top.
#[test]
fn back_in_rgb_the_brush_makes_a_layer_on_top() {
    let mut app = app("levels");
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.rgb", json!({})).unwrap();
    app.sync_views();
    let before = state(&app);
    assert_eq!(before.1, None);
    click(&mut app);
    let after = state(&app);
    assert_eq!((after.0.len(), &after.0[..before.0.len()]), (before.0.len() + 1, &before.0[..]));
    let top = app.session.active().unwrap().doc.layers.last().unwrap().clone();
    assert!(matches!(top.content, photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Vibrance { .. })), "{:?}", top.content);
    assert_eq!(after.1, Some(top.id));
}

#[test]
fn the_brush_leaves_the_layer_below_alone() {
    let mut app = app("levels");
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.sync_views();
    let doc = app.session.active().unwrap().doc.clone();
    let steps = state(&app).3;
    click(&mut app);
    assert!(app.dialog_open(), "the kind is not available in Grayscale");
    assert!(app.session.active().unwrap().doc == doc && state(&app).3 == steps, "nothing was painted");
}

#[test]
fn an_active_layer_that_stays_is_still_active() {
    let mut app = app("levels");
    let levels = app.session.active().unwrap().doc.layers[1].id;
    app.run("layer.select", json!({"layer": levels.0})).unwrap();
    app.run("image.mode.grayscale", json!({})).unwrap();
    assert_eq!((state(&app).1, state(&app).2), (Some(levels), 1));
}
