//! #11784: a Magic Wand press on a layer group with Sample All Layers off opens the reference's
//! alert with OK; any other press, refused or not, opens nothing.

use craft::imaging::ui::select::SelectionProbe;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::tools::selection::PcSelection;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const MESSAGE: &str = "Could not use the magic wand because the target is a group.";

/// A 64 x 64 document with one painted layer, grouped and targeted as a group.
fn grouped_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    app.ui.tool = Tool::MagicWand;
    app.sync_views();
    app
}

fn press(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 32.0, y: 32.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 32.0, y: 32.0 }, Modifiers::NONE);
}

/// The messages of the alerts open on the framework's dialog host.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

#[test]
fn a_group_target_without_sample_all_layers_opens_the_error_dialog() {
    let mut app = grouped_app();
    app.ui.tool_options.sample_all.magic_wand = false;
    let before = app.session.active().unwrap().history.past_len();
    press(&mut app);
    assert_eq!(alerts(&app), [MESSAGE]);
    assert_eq!(app.session.active().unwrap().history.past_len(), before, "no history step");
    assert!(app.session.active().unwrap().doc.selection.is_none(), "nothing selected");
}

#[test]
fn a_group_target_with_sample_all_layers_selects_without_a_dialog() {
    let mut app = grouped_app();
    app.ui.tool_options.sample_all.magic_wand = true;
    press(&mut app);
    assert!(alerts(&app).is_empty());
    assert!(app.session.active().unwrap().doc.selection.is_some(), "the composite was selected");
}

#[test]
fn a_press_on_a_pixel_layer_opens_no_dialog() {
    let mut app = grouped_app();
    let child = app.session.active().unwrap().doc.layers[1].children().unwrap()[0].id.0;
    app.run("layer.select", json!({"layer": child})).unwrap();
    app.ui.tool_options.sample_all.magic_wand = false;
    press(&mut app);
    assert!(alerts(&app).is_empty());
}

/// #27202: in a Bitmap document a press on the canvas, one beside it and one inside the selection all
/// open the alert, and the selection and the history stay.
#[test]
fn a_press_in_a_bitmap_document_opens_the_error_dialog() {
    for at in [32.0, -30.0, 8.0] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("image.mode.grayscale", json!({})).unwrap();
        app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
        // The task bar under the selection would cover the pressed point.
        app.ui.panels.context_task_bar = false;
        app.ui.tool = Tool::MagicWand;
        app.sync_views();
        let before = app.session.active().unwrap().history.past_len();
        tool_event(&mut app, ToolEvent::Down { x: at, y: at, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: at, y: at }, Modifiers::NONE);
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "press at {at}: {shown:?}");
        for word in ["Magic Wand", "Bitmap", "Grayscale"] {
            assert!(shown[0].contains(word), "press at {at}: {shown:?} names {word}");
        }
        let doc = app.session.active().unwrap();
        assert_eq!(doc.history.past_len(), before, "press at {at}: no history step");
        let bounds = doc.doc.selection.as_ref().map(|s| s.content_bounds());
        assert_eq!(bounds, Some(photocraft_geom::Rect::new(0, 0, 16, 16)), "press at {at}: selection unchanged");
    }
}

/// #27202: a refused press beside or on a moved floating piece leaves the piece floating and records no step.
#[test]
fn a_refused_press_beside_a_floating_piece_keeps_it_floating() {
    for at in [48.0, 10.0] {
        refused_press_keeps_the_piece_floating(at);
    }
}

/// A Bitmap document with a 16 x 16 piece floating at (4, 4) and the Magic Wand.
fn floating_bitmap_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    app.run("select.float", json!({"dx": 4, "dy": 4})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::MagicWand;
    app.sync_views();
    app
}

/// #27202: only the click is refused. A drag from on the floating piece still drops it and moves the outline.
#[test]
fn a_drag_from_on_a_floating_piece_moves_the_outline_in_a_bitmap_document() {
    let mut app = floating_bitmap_app();
    // Unsnapped, so the outline moves by exactly the drag.
    app.ui.extras.snap = false;
    let floating = |app: &PhotocraftApp| photocraft_engine::float_cmds::floating(app.session.active().unwrap()).is_some();
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(floating(&app), "the press alone keeps the piece");
    tool_event(&mut app, ToolEvent::Move { x: 24.0, y: 10.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(!floating(&app), "the first move drops the piece");
    tool_event(&mut app, ToolEvent::Up { x: 24.0, y: 10.0 }, Modifiers::NONE);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    let bounds = app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds());
    assert_eq!(bounds, Some(photocraft_geom::Rect::new(18, 4, 34, 20)), "the outline moved from the piece by the drag");
}

/// The drag above snaps the bounds the outline has once the piece drops: the moved pixels' where they are shown, and the
/// selection's own, here larger than its pixels, for a piece that has not moved.
#[test]
fn the_dragged_bounds_of_a_floating_piece_are_those_after_its_drop() {
    let bounds = |app: &PhotocraftApp| SelectionProbe::bounds(&PcSelection::of(app)).expect("a selection");
    for dx in [0, 4] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
        app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
        app.run("select.float", json!({"dx": dx, "dy": 0})).unwrap();
        let floating = bounds(&app);
        app.run("select.drop", json!({})).unwrap();
        assert_eq!(floating, bounds(&app), "moved by {dx}");
    }
}

fn refused_press_keeps_the_piece_floating(at: f64) {
    let mut app = floating_bitmap_app();
    let state = |app: &PhotocraftApp| {
        let doc = app.session.active().unwrap();
        (photocraft_engine::float_cmds::floating(doc).is_some(), doc.history.past_len(), doc.doc.selection.as_ref().map(|s| s.content_bounds()))
    };
    let before = state(&app);
    assert!(before.0, "the piece floats before the press");
    tool_event(&mut app, ToolEvent::Down { x: at, y: at, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: at, y: at }, Modifiers::NONE);
    let shown = alerts(&app);
    assert!(shown.len() == 1 && shown[0].contains("Bitmap"), "press at {at}: {shown:?}");
    assert_eq!(state(&app), before, "press at {at}");
}
