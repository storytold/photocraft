//! #28456: with no layer selected "Choose an object" in the options bar and "Apply to object" in the
//! task bar are greyed; a stroke still makes a new layer on top.

use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const CHOOSE: &str = "Choose an object and have the adjustment applied to it";
const APPLY: &str = "Apply to object";

/// The Adjustment Brush on a document with a Background and a pixel layer, which is active.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#806040"})).unwrap();
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    app
}

/// Whether the two buttons are enabled for the mouse, the keyboard and the accessibility tree.
fn enabled(app: Box<PhotocraftApp>) -> [bool; 2] {
    let mut h = Harness::builder().with_size(vec2(1600.0, 200.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            super::options_bar(ui, app, Tool::AdjustmentBrush);
            super::task_bar_contents(app, ui);
        },
        app,
    );
    h.run_steps(4);
    [CHOOSE, APPLY].map(|label| !h.get_by_label(label).accesskit_node().is_disabled())
}

#[test]
fn both_buttons_need_a_selected_layer() {
    let mut none = app();
    none.run("select.deselectLayers", json!({})).unwrap();
    assert_eq!(none.session.active().unwrap().active_layer, None);
    assert_eq!(enabled(none), [false, false], "no layer");

    assert_eq!(enabled(app()), [true, true], "a pixel layer");
    let mut background = app();
    let id = background.session.active().unwrap().doc.layers[0].id.0;
    background.run("layer.select", json!({"layer": id})).unwrap();
    assert_eq!(enabled(background), [true, true], "the Background");
    let mut both = app();
    let id = both.session.active().unwrap().doc.layers[0].id.0;
    both.run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    assert_eq!(enabled(both), [true, true], "two layers");
}

#[test]
fn a_stroke_without_a_layer_makes_one_on_top() {
    let mut app = app();
    // On before the layer was deselected: the greyed button must not leave the stroke looking for an object.
    app.ui.tool_options.adjustment_brush_choose_object = true;
    app.run("select.deselectLayers", json!({})).unwrap();
    let layers = app.session.active().unwrap().doc.layers.len();
    tool_event(&mut app, ToolEvent::Down { x: 80.0, y: 80.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 80.0, y: 80.0 }, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers.len(), layers + 1, "{}", app.ui.status);
    assert_eq!(st.active_layer, st.doc.layers.last().map(|layer| layer.id));
    let mask = &st.doc.layers.last().unwrap().mask.as_ref().unwrap().surface;
    assert!(mask.sample_channel(80, 80, 0) > mask.sample_channel(2, 2, 0), "a dab where the stroke was, not an object");
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "the mode ended with the selection");
}
