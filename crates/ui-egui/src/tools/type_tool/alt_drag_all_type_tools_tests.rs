//! #29448: which Alt+drags of the Vertical Type and Horizontal Type Mask tools skip the Paragraph
//! Text Size dialog. The dialog itself is covered with the Vertical Type tool in
//! `dialogs/paragraph_text_size/tests.rs`, with the Horizontal Type Mask tool in
//! `vertical_mask_alt_drag_tests.rs`.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId, text::TextShape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;

/// Alt+drag from (200, 100) to `to` with `tool` in a new document; the shape it made at once.
fn made_at_once(tool: Tool, to: [f64; 2]) -> TextShape {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 100.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::ALT);
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "{tool:?} to {to:?} opens no dialog");
    let id = app.ui.text_edit.as_ref().expect("the release starts the text").layer;
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Text(t) => t.shape.clone(),
        _ => panic!("not a type layer"),
    }
}

/// Not measured: a drag up or to the left keeps the plain box. An Alt+click still makes point text.
#[test]
fn an_alt_drag_up_or_left_and_an_alt_click_open_no_dialog() {
    for tool in [Tool::VerticalType, Tool::HorizontalTypeMask] {
        for to in [[250.0, 50.0], [150.0, 150.0]] {
            assert!(matches!(made_at_once(tool, to), TextShape::Box { width: 50.0, height: 50.0, .. }), "{tool:?} to {to:?}: the dragged box");
        }
        assert!(matches!(made_at_once(tool, [200.0, 100.0]), TextShape::Point), "{tool:?}: a click makes point text");
    }
}
