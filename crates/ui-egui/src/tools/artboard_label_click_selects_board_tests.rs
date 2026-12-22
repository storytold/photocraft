//! A click on an artboard's name label with the Artboard tool selects the board itself, also while a layer inside it is
//! the selected one (#25453).

use super::*;
use crate::canvas::testing::{self, ToolEvent, tool_event};

struct Rig {
    app: Box<PhotocraftApp>,
    board1: LayerId,
    a: LayerId,
    b: LayerId,
    board2: LayerId,
    c: LayerId,
}

/// The issue's document: Board1 (50,50-450,450) holds A and B, Board2 (550,50-950,450) holds C, on 1000x700.
fn rig() -> Rig {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    let mut board = |name: &str, x: i64, layers: &[&str]| {
        let board = app.run("layer.new.artboard", json!({"name": name, "rect": [x, 50, 400, 400]})).unwrap()["layer"].as_u64().unwrap();
        let ids: Vec<LayerId> = layers
            .iter()
            .map(|layer| {
                app.run("layer.select", json!({"layer": board})).unwrap();
                app.run("layer.new.layer", json!({"name": layer})).unwrap();
                app.run("select.rect", json!({"x": x + 50, "y": 100, "width": 100, "height": 100})).unwrap();
                app.run("edit.fill", json!({"color": "#c02020"})).unwrap();
                app.run("select.deselect", json!({})).unwrap();
                app.session.active().unwrap().active_layer.unwrap()
            })
            .collect();
        (LayerId(board), ids)
    };
    let (board1, first) = board("Board1", 50, &["A", "B"]);
    let (board2, second) = board("Board2", 550, &["C"]);
    let doc = &app.session.active().unwrap().doc;
    assert!(first.iter().all(|&id| doc.artboard_of(id) == Some(board1)) && doc.artboard_of(second[0]) == Some(board2));
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    Rig { app, board1, a: first[0], b: first[1], board2, c: second[0] }
}

impl Rig {
    fn select(&mut self, layers: &[LayerId]) {
        self.app.run("layer.select", json!({"layer": layers[0].0})).unwrap();
        for layer in &layers[1..] {
            self.app.run("layer.select", json!({"layer": layer.0, "mode": "toggle"})).unwrap();
        }
        assert_eq!(self.selected().len(), layers.len());
        testing::shown(&mut self.app);
    }

    fn selected(&self) -> Vec<LayerId> {
        self.app.session.active().unwrap().selected_layers().to_vec()
    }

    fn steps(&self) -> usize {
        self.app.session.active().unwrap().history.past_len()
    }

    fn rect(&self, board: LayerId) -> photocraft_geom::Rect {
        self.app.session.active().unwrap().doc.layer(board).unwrap().artboard().unwrap().rect
    }

    /// A press on `board`'s name, a move by `by` and the release.
    fn press_label(&mut self, board: LayerId, by: f64) {
        let zoom = testing::view(&self.app).expect("the canvas was shown").zoom;
        let rect = self.rect(board);
        let (x, y) = (f64::from(rect.x0) + 8.0 / zoom, f64::from(rect.y0) - 10.0 / zoom);
        let none = egui::Modifiers::NONE;
        tool_event(&mut self.app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
        if by != 0.0 {
            tool_event(&mut self.app, ToolEvent::Move { x, y: y + by, pressure: 1.0 }, none);
        }
        tool_event(&mut self.app, ToolEvent::Up { x, y: y + by }, none);
    }
}

#[test]
fn a_click_on_the_label_selects_the_board_of_the_selected_layers() {
    for case in 0..3 {
        // A new document each time: a second press right after the first is a double click, which renames the board.
        let mut rig = rig();
        let layers = [vec![rig.a], vec![rig.a, rig.b], vec![rig.board1, rig.a]][case].clone();
        rig.select(&layers);
        let steps = rig.steps();
        rig.press_label(rig.board1, 0.0);
        assert_eq!(rig.selected(), [rig.board1], "the board is the only selected layer, was {layers:?}");
        assert_eq!(rig.app.session.active().unwrap().active_layer, Some(rig.board1));
        assert_eq!(rig.steps(), steps, "no history state");
    }
}

#[test]
fn a_click_on_another_boards_label_selects_that_board() {
    let mut rig = rig();
    rig.select(&[rig.a]);
    let steps = rig.steps();
    rig.press_label(rig.board2, 0.0);
    assert_eq!(rig.selected(), [rig.board2]);
    assert_eq!(rig.steps(), steps, "no history state");
}

/// Not measured, so as before.
#[test]
fn a_click_on_a_label_keeps_a_selection_across_boards() {
    let mut rig = rig();
    rig.select(&[rig.c, rig.a]);
    let across = rig.selected();
    rig.press_label(rig.board1, 0.0);
    assert_eq!(rig.selected(), across);
}

/// Not measured, so as before: the board moves and the layer in it stays selected.
#[test]
fn a_drag_of_the_label_keeps_the_layer_selected() {
    let mut rig = rig();
    rig.select(&[rig.a]);
    let before = rig.rect(rig.board1);
    rig.press_label(rig.board1, 150.0);
    assert!(rig.rect(rig.board1).y0 > before.y0, "the drag moves the board");
    assert_eq!(rig.selected(), [rig.a]);
}
