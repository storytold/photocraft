//! An Artboard label drag records a Move, while property edits keep their own history name (#25455).

use super::*;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use egui::Modifiers;

#[test]
fn dragging_the_label_records_one_move_and_undo_restores_the_board_and_its_pixels() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    let child = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 160, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#c02020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let board = LayerId(app.run("layer.new.artboardFromLayers", json!({"name": "Board 1"})).unwrap()["layer"].as_u64().unwrap());
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);

    let bounds = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        let rect = doc.layer(board).unwrap().artboard().unwrap().rect;
        let pixels = doc.layer(child).unwrap().surface().unwrap().content_bounds();
        (rect, pixels)
    };
    let before = bounds(&app);
    let steps = app.session.active().unwrap().history.past_len();
    // Press on the name above the top-left corner, then drag left and down.
    let zoom = testing::view(&app).unwrap().zoom;
    let x = f64::from(before.0.x0) + 8.0 / zoom;
    let y = f64::from(before.0.y0) - 10.0 / zoom;
    tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: x - 15.0, y: y + 10.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: x - 30.0, y: y + 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: x - 30.0, y: y + 20.0 }, Modifiers::NONE);

    assert_eq!(bounds(&app), (before.0.translate(-30, 20), before.1.translate(-30, 20)));
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Move"));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(bounds(&app), before);
}

#[test]
fn editing_board_properties_keeps_the_edit_label() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [100, 100, 160, 100]})).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    for params in [
        json!({"historyName": "Unknown", "x": 80}),
        json!({"historyName": "Move", "x": 80, "width": 180}),
        json!({"historyName": "Move", "x": 80, "moveContents": false}),
    ] {
        assert!(app.run("layer.artboard.set", params).is_err());
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
    }
    for params in [json!({"width": 180}), json!({"background": "black"}), json!({"x": 80, "historyName": null})] {
        let steps = app.session.active().unwrap().history.past_len();
        app.run("layer.artboard.set", params).unwrap();
        let history = &app.session.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1);
        assert_eq!(history.undo_label(), Some("Edit Artboard"));
    }
}
