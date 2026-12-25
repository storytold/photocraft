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

/// With two boards selected, a click on one's label keeps both selected, a drag of it moves both in one "Move" step and
/// keeps the selection, and an ⌥-drag moves a copy of each instead. No board has a handle to resize it (#33193).
#[test]
fn dragging_one_of_two_selected_boards_moves_both() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
    let ids = [[50, 50, 200, 200], [400, 120, 100, 100]].map(|rect| {
        let params = json!({"rect": rect});
        app.run("layer.new.artboard", params).unwrap()["layer"].as_u64().unwrap()
    });
    app.run("layer.select", json!({"layers": ids})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);

    let rect = |app: &PhotocraftApp, id: LayerId| app.session.active().unwrap().doc.layer(id).unwrap().artboard().unwrap().rect;
    let boards = |app: &PhotocraftApp| ids.map(|id| rect(app, LayerId(id)));
    let selected = |app: &PhotocraftApp| {
        let mut ids = app.session.active().unwrap().selected_layers().to_vec();
        ids.sort_unstable();
        ids
    };
    let history = |app: &PhotocraftApp| {
        let history = &app.session.active().unwrap().history;
        (history.past_len(), history.undo_label().map(str::to_owned))
    };
    let drag = |app: &mut PhotocraftApp, [x, y]: [f64; 2], by: f64, mods: Modifiers| {
        tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
        tool_event(app, ToolEvent::Move { x: x + by / 2.0, y: y + by / 2.0, pressure: 1.0 }, mods);
        tool_event(app, ToolEvent::Move { x: x + by, y: y + by, pressure: 1.0 }, mods);
        tool_event(app, ToolEvent::Up { x: x + by, y: y + by }, mods);
    };
    let zoom = testing::view(&app).unwrap().zoom;
    let label = |app: &PhotocraftApp, i: usize| [f64::from(boards(app)[i].x0) + 8.0 / zoom, f64::from(boards(app)[i].y0) - 10.0 / zoom];
    let (before, start) = (boards(&app), history(&app).0);

    // Label 1 first: a press on it right after a click on it would be the second of a double click, the name's own.
    for i in [1, 0] {
        let at = label(&app, i);
        drag(&mut app, at, 0.0, Modifiers::NONE);
        assert_eq!((selected(&app), history(&app).0), (ids.map(LayerId).to_vec(), start), "a click on label {i}");
    }
    let at = label(&app, 1);
    drag(&mut app, at, 20.0, Modifiers::NONE);
    let moved = before.map(|r| r.translate(20, 20));
    assert_eq!((boards(&app), selected(&app)), (moved, ids.map(LayerId).to_vec()));
    assert_eq!(history(&app), (start + 1, Some("Move".to_owned())));

    let at = label(&app, 1);
    drag(&mut app, at, 40.0, Modifiers::ALT);
    assert_eq!(boards(&app), moved, "the originals stay");
    let mut copies: Vec<_> = selected(&app).into_iter().map(|id| rect(&app, id)).collect();
    copies.sort_unstable_by_key(|r| r.x0);
    assert_eq!(copies, moved.map(|r| r.translate(40, 40)), "a copy of each moved");
    assert_eq!(history(&app), (start + 2, Some("Move".to_owned())));

    // Where one selected board has its right handle.
    app.run("edit.undo", json!({})).unwrap();
    app.run("layer.select", json!({"layers": ids})).unwrap();
    for i in [0, 1] {
        let before = boards(&app);
        let r = before[i];
        drag(&mut app, [f64::from(r.x1) - 1.0, f64::from(r.y0 + r.y1) / 2.0], 20.0, Modifiers::NONE);
        assert_eq!(boards(&app), before.map(|r| r.translate(20, 20)), "from the edge of board {i}");
        app.run("layer.select", json!({"layers": ids})).unwrap();
        app.ui.tool = Tool::Artboard;
    }
}
