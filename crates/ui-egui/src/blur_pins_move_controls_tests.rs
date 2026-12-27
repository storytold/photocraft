//! #22805: with a Blur Gallery dialog open, a press on the canvas is for the pins. The Move tool's transform controls
//! were shown above the pins, so a press on the layer's edge started a Free Transform and moved the layer.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{clear_of_dialogs, shown};
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// The left edge of the square the layer holds, at its middle.
const EDGE: [f64; 2] = [40.0, 150.0];

/// A 400 × 300 document whose active layer holds a red square (40..140, 100..200), under the Move tool with Show
/// Transform Controls on, at 100%.
fn square_under_move_controls() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.tool_options.move_auto_select = false;
    app.ui.panels.context_task_bar = false;
    app.ui.extras.snap = false;
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    shown(&mut app);
    app
}

/// The active layer's content bounds.
fn layer_bounds(app: &PhotocraftApp) -> photocraft_geom::Rect {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

/// A drag from the square's left edge 20 pixels into it, with the edge in the strip a dialog leaves free.
fn drag_the_edge(app: &mut PhotocraftApp) {
    clear_of_dialogs(app, EDGE);
    let to = [EDGE[0] + 20.0, EDGE[1]];
    tool_event(app, ToolEvent::Down { x: EDGE[0], y: EDGE[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

/// Without a dialog the same drag grabs the controls' edge, so the drag below reaches the place the box would take.
#[test]
fn without_a_dialog_the_edge_drag_transforms_the_layer() {
    let mut app = square_under_move_controls();
    drag_the_edge(&mut app);
    assert!(app.ui.transform.is_some(), "the press on the edge starts a Free Transform");
}

#[test]
fn with_a_blur_gallery_dialog_open_a_press_on_the_layer_edge_leaves_the_layer() {
    for command in [crate::blur_pins::COMMAND, crate::blur_pins::IRIS, crate::blur_pins::SPIN, crate::blur_pins::TILT] {
        let mut app = square_under_move_controls();
        let before = layer_bounds(&app);
        let steps = app.session.active().unwrap().history.past_len();
        crate::filter_dialog::open(&mut app, command).unwrap();
        shown(&mut app);
        drag_the_edge(&mut app);
        assert!(app.ui.transform.is_none(), "{command}: the press on the layer's edge started a Free Transform");
        assert_eq!(layer_bounds(&app), before, "{command}: the layer moved");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{command}: the drag added a history step");
        assert!(app.framework.dialogs.get::<HostedParamDialog>().is_some(), "{command}: the dialog is still open");
    }
}
