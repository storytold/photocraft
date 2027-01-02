use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{click, move_to};
use crate::state::Tool;

/// A 200 by 200 document with the Move tool current and Auto-Select on.
pub(super) fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app
}

pub(super) fn paint(app: &mut PhotocraftApp, bounds: Rect) -> LayerId {
    let layer = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.session
        .edit("Paint fixture", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    layer
}

/// Drawn on the canvas: the pointer and the held key reach the rollover through its own pass.
#[test]
fn hover_with_transform_controls_and_auto_select_off_does_not_select_on_click() {
    let mut app = app();
    let bounds = Rect::new(60, 80, 100, 115);
    let painted = paint(&mut app, bounds);
    paint(&mut app, Rect::new(150, 60, 195, 110));
    app.ui.tool_options.move_auto_select = false;
    app.ui.tool_options.move_show_transform = true;
    let at = [80.0, 95.0];

    move_to(&mut app, at, Modifiers::NONE);
    assert_eq!(app.canvas_hover_layer, Some(painted));
    assert_eq!(super::target(&mut app, Some(at), false, false), Some(bounds));
    let st = app.session.active().unwrap();
    let (before, active, history) = (st.doc.clone(), st.active_layer, st.history.past_len());
    assert_ne!(active, Some(painted));
    click(&mut app, at, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc, before);
    assert_eq!(st.active_layer, active);
    assert_eq!(st.history.past_len(), history);

    app.ui.tool_options.move_show_transform = false;
    move_to(&mut app, at, Modifiers::NONE);
    assert_eq!(app.canvas_hover_layer, None);
    move_to(&mut app, at, Modifiers::COMMAND);
    assert_eq!(app.canvas_hover_layer, Some(painted));

    app.ui.tool_options.move_auto_select = true;
    move_to(&mut app, at, Modifiers::NONE);
    assert_eq!(app.canvas_hover_layer, Some(painted));
    move_to(&mut app, at, Modifiers::COMMAND);
    assert_eq!(app.canvas_hover_layer, None);
}
