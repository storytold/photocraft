//! #33236: with a shape tool in Path mode, Delete removes the shape just drawn from the Work Path, then the rest of the
//! path, never the layer. In Shape mode, and with no path left, it deletes the layer.

use craft::draw::ui::VectorMode;
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

#[test]
fn delete_in_path_mode_removes_the_drawn_line_then_the_path_and_keeps_the_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Line;
    app.ui.tool_options.shape_mode = VectorMode::Path;
    let layers = app.session.active().unwrap().doc.layer_count();
    let mut left = Vec::new();
    for y in [20.0, 60.0, 100.0] {
        left.push(app.session.active().unwrap().doc.work_path.clone());
        testing::press(&mut app, [20.0, y], Modifiers::NONE);
        testing::move_to(&mut app, [120.0, y + 20.0], Modifiers::NONE);
        testing::release(&mut app, [120.0, y + 20.0], Modifiers::NONE);
    }
    let two_lines = left.pop().unwrap();
    assert!(two_lines.is_some());

    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.work_path, two_lines, "only the last line goes");
    assert_eq!((st.doc.layer_count(), st.history.undo_label()), (layers, Some("Delete Selection")));

    // In Shape mode the key keeps deleting the layer.
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers - 1);
    app.run("edit.undo", json!({})).unwrap();
    app.ui.tool_options.shape_mode = VectorMode::Path;

    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.work_path, None, "the next press deletes the rest");
    assert_eq!((st.doc.layer_count(), st.history.undo_label()), (layers, Some("Delete Path")));

    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers - 1, "with no path left the layer goes");
}
