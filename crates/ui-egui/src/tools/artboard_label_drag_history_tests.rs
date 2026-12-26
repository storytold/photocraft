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
        assert_eq!(selected(&app), ids.map(LayerId).to_vec(), "the selection after the edge of board {i}");
        assert_eq!(history(&app), (start + 2 + i, Some("Move".to_owned())), "one Move step for the edge of board {i}");
        app.run("layer.select", json!({"layers": ids})).unwrap();
        app.ui.tool = Tool::Artboard;
    }
}

/// Two selected boards in an 800 × 600 document, the Artboard tool active; the app and the boards' ids.
fn two_selected_boards() -> (PhotocraftApp, [u64; 2]) {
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
    (*app, ids)
}

/// An ⌥-drag of the first board's label by 40 pixels.
fn alt_drag_first_label(app: &mut PhotocraftApp, first: u64) {
    let zoom = testing::view(app).unwrap().zoom;
    let rect = app.session.active().unwrap().doc.layer(LayerId(first)).unwrap().artboard().unwrap().rect;
    let (x, y) = (f64::from(rect.x0) + 8.0 / zoom, f64::from(rect.y0) - 10.0 / zoom);
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Move { x: x + 20.0, y: y + 20.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Move { x: x + 40.0, y: y + 40.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Up { x: x + 40.0, y: y + 40.0 }, Modifiers::ALT);
}

/// With the history full, an ⌥-drag of two selected boards is still one "Move" step: one Undo takes the copies away,
/// also with room for one past state only. The history's limit is the same afterwards.
#[test]
fn an_alt_drag_of_two_boards_is_one_step_with_the_history_full() {
    for cap in [None, Some(2)] {
        let (mut app, ids) = two_selected_boards();
        let limit = {
            let st = app.session.active_mut().unwrap();
            let limit = cap.unwrap_or(st.history.past_len() + 1);
            st.history.max_states = limit;
            limit
        };
        alt_drag_first_label(&mut app, ids[0]);
        let st = app.session.active().unwrap();
        let copies = st.selected_layers().to_vec();
        assert_eq!(copies.len(), 2, "limit {limit}");
        assert!(copies.iter().all(|copy| !ids.contains(&copy.0)), "the copies are selected, limit {limit}");
        // The Move step took the oldest state with it: the history is full again.
        assert_eq!((st.history.past_len(), st.history.undo_label(), st.history.max_states), (limit - 1, Some("Move"), limit));
        app.run("edit.undo", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(copies.iter().all(|copy| doc.layer(*copy).is_none()), "one Undo takes both copies away, limit {limit}");
        assert!(ids.iter().all(|id| doc.layer(LayerId(*id)).is_some()));
    }
}

/// A layer linked to a selected board comes along when the boards are dragged, also when it is not selected; an ⌥-drag
/// copies it too and leaves the original.
#[test]
fn dragging_selected_boards_takes_a_linked_layer_along() {
    for alt in [false, true] {
        // The loose layer comes first, so that it is not made inside a board.
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
        let other = LayerId(app.run("layer.new.layer", json!({"name": "Linked"})).unwrap()["layer"].as_u64().unwrap());
        app.run("select.rect", json!({"x": 600, "y": 400, "width": 50, "height": 50})).unwrap();
        app.run("edit.fill", json!({"color": "#c02020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        let ids = [[50, 50, 200, 200], [400, 120, 100, 100]].map(|rect| {
            let params = json!({"rect": rect});
            app.run("layer.new.artboard", params).unwrap()["layer"].as_u64().unwrap()
        });
        assert!(app.session.active().unwrap().doc.layers.iter().any(|layer| layer.id == other), "the layer is on the top level");
        app.run("layer.select", json!({"layers": [ids[0], other.0]})).unwrap();
        app.run("layer.linkLayers", json!({})).unwrap();
        app.run("layer.select", json!({"layers": ids})).unwrap();
        app.sync_views();
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app.ui.tool = Tool::Artboard;
        testing::shown(&mut app);
        let at = |app: &PhotocraftApp| app.session.active().unwrap().doc.layer(other).unwrap().clone();
        let before = at(&app);
        let boards = |app: &PhotocraftApp| ids.map(|id| app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().artboard().unwrap().rect);
        let rects = boards(&app);
        let modifiers = if alt { Modifiers::ALT } else { Modifiers::NONE };
        let zoom = testing::view(&app).unwrap().zoom;
        let (x, y) = (f64::from(rects[0].x0) + 8.0 / zoom, f64::from(rects[0].y0) - 10.0 / zoom);
        tool_event(&mut app, ToolEvent::Down { x, y, pressure: 1.0 }, modifiers);
        tool_event(&mut app, ToolEvent::Move { x: x + 20.0, y: y + 20.0, pressure: 1.0 }, modifiers);
        tool_event(&mut app, ToolEvent::Move { x: x + 40.0, y: y + 40.0, pressure: 1.0 }, modifiers);
        tool_event(&mut app, ToolEvent::Up { x: x + 40.0, y: y + 40.0 }, modifiers);
        if !alt {
            assert_eq!(boards(&app), rects.map(|r| r.translate(40, 40)), "the boards moved");
        }
        let after = at(&app);
        let bounds = |layer: &photocraft_doc::Layer| layer.surface().unwrap().content_bounds();
        assert!(bounds(&before).width() > 0, "the linked layer has pixels");
        let moved = bounds(&before).translate(40, 40);
        assert_eq!(bounds(&after), if alt { bounds(&before) } else { moved }, "alt {alt}");
        let st = app.session.active().unwrap();
        let copied =
            st.selected_layers().iter().filter_map(|id| st.doc.layer(*id)).any(|l| l.id != other && l.surface().is_some_and(|s| s.content_bounds() == moved));
        assert_eq!(copied, alt, "a moved copy of the linked layer, alt {alt}");
        assert_eq!(after.link_group, before.link_group, "alt {alt}");
    }
}

/// The Background selected with two boards does not stop an ⌥-drag: its copy is an ordinary layer, so all three are
/// copied in one "Move" step and the Background stays.
#[test]
fn an_alt_drag_of_two_boards_and_the_background_copies_all_three() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    let ids = [[50, 50, 200, 200], [400, 120, 100, 100]].map(|rect| {
        let params = json!({"rect": rect});
        app.run("layer.new.artboard", params).unwrap()["layer"].as_u64().unwrap()
    });
    assert!(app.session.active().unwrap().doc.background().is_some_and(|b| b.id == background), "the boards leave the Background");
    app.run("layer.select", json!({"layers": [ids[0], ids[1], background.0]})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    let (steps, layers) = {
        let st = app.session.active().unwrap();
        (st.history.past_len(), st.doc.layers.len())
    };
    alt_drag_first_label(&mut app, ids[0]);
    let st = app.session.active().unwrap();
    let copies = st.selected_layers().to_vec();
    assert_eq!(copies.len(), 3, "a copy of each");
    assert!(copies.iter().all(|copy| copy.0 != background.0 && !ids.contains(&copy.0)), "the copies are selected");
    assert_eq!(st.doc.layers.len(), layers + 3);
    assert!(st.doc.is_background(background), "the Background stays");
    assert_eq!((st.history.past_len(), st.history.undo_label()), (steps + 1, Some("Move")));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers, "one Undo takes the copies away");
}

/// Boards that can't move are not copied either: the failed ⌥-drag leaves no Duplicate in the history or for an Action
/// being recorded.
#[test]
fn an_alt_drag_of_position_locked_boards_leaves_nothing_behind() {
    let (mut app, ids) = two_selected_boards();
    for id in ids {
        app.run("layer.setProps", json!({"layer": id, "locks": {"position": true}})).unwrap();
    }
    // A step taken back, so that there is a Redo state for the failed drag to keep.
    app.run("layer.setProps", json!({"layer": ids[0], "name": "Renamed"})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.run("layer.select", json!({"layers": ids})).unwrap();
    assert!(app.session.active().unwrap().history.can_redo());
    let (steps, journal, layers) = {
        let st = app.session.active().unwrap();
        (st.history.past_len(), app.session.journal.len(), st.doc.layers.len())
    };
    alt_drag_first_label(&mut app, ids[0]);
    let st = app.session.active().unwrap();
    assert!(st.history.can_redo(), "the refused drag keeps the Redo states");
    assert_eq!((st.history.past_len(), app.session.journal.len(), st.doc.layers.len()), (steps, journal, layers));
    let mut selected = st.selected_layers().to_vec();
    selected.sort_unstable();
    assert_eq!(selected, ids.map(LayerId).to_vec());
}
