//! Shift during an Artboard label drag (#25456): pressed after the press it keeps the board on the axis the pointer
//! went further along; without it the move is free.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;

/// Drags the issue's "Board2" (550,50-950,450) by its label by `by`, with `shift` down from the second move on:
/// how far the board moved.
fn label_drag(by: [f64; 2], shift: bool) -> [i64; 2] {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    let board = app.run("layer.new.artboard", json!({"name": "Board2", "rect": [550, 50, 400, 400]})).unwrap();
    let board = LayerId(board["layer"].as_u64().unwrap());
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    let origin = |app: &PhotocraftApp| {
        let rect = app.session.active().unwrap().doc.layer(board).unwrap().artboard().unwrap().rect;
        [i64::from(rect.x0), i64::from(rect.y0)]
    };
    let before = origin(&app);
    let zoom = testing::view(&app).expect("the canvas was shown").zoom;
    let (x, y) = (before[0] as f64 + 8.0 / zoom, before[1] as f64 - 10.0 / zoom);
    let (to_x, to_y) = (x + by[0], y + by[1]);
    let mods = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: to_x, y: to_y, pressure: 1.0 }, mods);
    tool_event(&mut app, ToolEvent::Up { x: to_x, y: to_y }, mods);
    let after = origin(&app);
    [after[0] - before[0], after[1] - before[1]]
}

#[test]
fn shift_after_the_first_move_keeps_a_label_drag_on_one_axis() {
    assert_eq!(label_drag([60.0, 15.0], true), [60, 0], "a mostly horizontal drag");
    assert_eq!(label_drag([15.0, 60.0], true), [0, 60], "a mostly vertical drag");
    assert_eq!(label_drag([60.0, 15.0], false), [60, 15], "without Shift the move is free");
}
