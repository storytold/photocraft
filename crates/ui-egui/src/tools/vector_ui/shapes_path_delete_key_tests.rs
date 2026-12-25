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
    let draw = |app: &mut PhotocraftApp, y: f64| {
        testing::press(app, [20.0, y], Modifiers::NONE);
        testing::move_to(app, [120.0, y + 20.0], Modifiers::NONE);
        testing::release(app, [120.0, y + 20.0], Modifiers::NONE);
    };
    // A line on its own: the path goes with it.
    draw(&mut app, 20.0);
    assert!(app.session.active().unwrap().doc.work_path.is_some());
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!((&st.doc.work_path, st.doc.layer_count(), st.history.undo_label()), (&None, layers, Some("Delete Selection")));

    draw(&mut app, 20.0);
    draw(&mut app, 60.0);
    let two_lines = app.session.active().unwrap().doc.work_path.clone();
    draw(&mut app, 100.0);

    // A pixel selection keeps the key.
    app.run("select.all", json!({})).unwrap();
    let three_lines = app.session.active().unwrap().doc.work_path.clone();
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.work_path, three_lines);
    app.run("select.deselect", json!({})).unwrap();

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
