//! #27725: Copy Complete Stroke in the Pen's and Path Selection's canvas menus is live on a shape
//! layer without a stroke, and copies "no stroke".

use serde_json::json;

use super::available;
use super::tests::{open_here, pen_clicks, pick};
use crate::PhotocraftApp;
use crate::state::Tool;

const COPY: &str = "path.style.copyStroke";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app
}

/// A rectangle shape layer without a stroke, active.
fn add_shape(app: &mut PhotocraftApp) {
    app.run("shape.create", json!({"kind": "rect", "rect": [50, 50, 100, 100], "fill": "#ff0000"})).unwrap();
}

/// Is Copy Complete Stroke live in `tool`'s menu?
fn live(app: &mut PhotocraftApp, tool: Tool) -> bool {
    app.ui.tool = tool;
    assert!(open_here(app, tool, [10.0, 10.0]), "{tool:?}");
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    available(app, &menu, COPY)
}

#[test]
fn a_shape_without_a_stroke_copies_from_the_pen_and_path_selection() {
    for tool in [Tool::Pen, Tool::PathSelection] {
        let mut app = app();
        add_shape(&mut app);
        assert!(live(&mut app, tool), "{tool:?}");
        let history = app.session.active().unwrap().history.past_len();
        pick(&mut app, COPY);
        assert!(!app.ui.status_error, "{tool:?}: {}", app.ui.status);
        assert_eq!(app.session.active().unwrap().history.past_len(), history, "{tool:?}: copy adds no history");
        assert!(matches!(app.session.path_stroke_clipboard, Some((None, _))), "{tool:?}");

        // Pasting "no stroke" takes the target's stroke away.
        app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "stroke": {"width": 3, "color": "#0000ff"}})).unwrap();
        let pasted = app.session.execute("path.style.pasteStroke", json!({})).unwrap();
        assert!(pasted["stroke"].is_null(), "{tool:?}: {pasted}");
    }
}

#[test]
fn it_stays_greyed_on_a_pixel_layer_and_while_a_path_is_drawn() {
    let mut pixel = app();
    assert!(!live(&mut pixel, Tool::Pen), "pixel layer");

    let mut drawing = app();
    add_shape(&mut drawing);
    pen_clicks(&mut drawing, &[(5.0, 5.0), (30.0, 5.0)]);
    assert!(super::pen_pending(&drawing), "the path is still being drawn");
    assert!(!live(&mut drawing, Tool::Pen), "pending path");
}
