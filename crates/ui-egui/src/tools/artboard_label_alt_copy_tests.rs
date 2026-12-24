//! ⌥-drag of an artboard's name label with the Artboard tool (#25457): a copy of the board with its contents lands
//! at the dropped place, above the original, which keeps its place and contents. The copy is the only selected layer,
//! the copy and its move are one history state, and an undo takes the copy away.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{self, ToolEvent, tool_event};
use crate::state::Tool;

/// The issue's second board: "Board2" at 550,50-950,450 holding the layer "C" (600,100-700,200), on a 1000x700
/// canvas, with the Artboard tool selected and the board active. Returns the app and the board.
fn board() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let s = &mut app.session;
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "C"})).unwrap();
    s.execute("select.rect", json!({"x": 600, "y": 100, "width": 100, "height": 100})).unwrap();
    s.execute("edit.fill", json!({"color": "#20a040"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let board = LayerId(s.execute("layer.new.artboardFromLayers", json!({"name": "Board2"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("layer.artboard.set", json!({"layer": board.0, "rect": [550, 50, 400, 400], "moveContents": false})).unwrap();
    s.execute("layer.select", json!({"layer": board.0})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Artboard;
    testing::shown(&mut app);
    (app, board)
}

fn doc(app: &PhotocraftApp) -> &photocraft_doc::Document {
    &app.session.active().unwrap().doc
}

fn rect(app: &PhotocraftApp, board: LayerId) -> photocraft_geom::Rect {
    doc(app).layer(board).and_then(|l| l.artboard()).unwrap().rect
}

/// The boards, top of the stack first: id, name and rect.
fn boards(app: &PhotocraftApp) -> Vec<(LayerId, String, photocraft_geom::Rect)> {
    doc(app).artboards().into_iter().rev().map(|(id, name, board)| (id, name.to_string(), board.rect)).collect()
}

/// The names of the layers inside `board`, and the bounds of their pixels.
fn contents(app: &PhotocraftApp, board: LayerId) -> Vec<(String, Option<photocraft_geom::Rect>)> {
    let children = doc(app).layer(board).and_then(|l| l.children()).unwrap_or_default();
    children.iter().map(|l| (l.name.clone(), l.surface().map(|s| s.content_bounds()))).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A drag from `from` by `by` in document coordinates with `mods` held throughout.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], by: [f64; 2], mods: egui::Modifiers) {
    let to = [from[0] + by[0], from[1] + by[1]];
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: from[0] + by[0] / 2.0, y: from[1] + by[1] / 2.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

/// A point on the board's name label: just above its top-left corner on screen, where the name shows.
fn on_label(app: &PhotocraftApp, board: LayerId) -> [f64; 2] {
    let zoom = testing::view(app).expect("the canvas was shown").zoom;
    let r = rect(app, board);
    [f64::from(r.x0) + 8.0 / zoom, f64::from(r.y0) - 10.0 / zoom]
}

#[test]
fn an_alt_drag_of_the_label_drops_a_copy_with_its_contents_and_keeps_the_original() {
    let (mut app, board) = board();
    let (before, inside, s0) = (rect(&app, board), contents(&app, board), steps(&app));
    let from = on_label(&app, board);
    drag(&mut app, from, [0.0, 150.0], egui::Modifiers::ALT);
    assert_eq!(rect(&app, board), before, "the original keeps its place");
    assert_eq!(contents(&app, board), inside, "the original keeps its contents");
    let all = boards(&app);
    assert_eq!(all.len(), 2, "one new board: {all:?}");
    let (copy, name, at) = all[0].clone();
    assert_eq!(all[1].0, board, "the copy is above the original in the stack");
    assert_eq!(name, "Board2 copy");
    assert!(at.y0 > before.y0 && at.x0 == before.x0, "the copy is where the drag ended, below the original: {at:?}");
    assert_eq!((at.width(), at.height()), (before.width(), before.height()), "the copy has the original's size");
    let copied = contents(&app, copy);
    assert_eq!(copied.len(), inside.len(), "every layer is copied");
    for ((name, bounds), (orig_name, orig_bounds)) in copied.iter().zip(&inside) {
        assert_eq!(name, orig_name, "the copies keep their names");
        let (b, o) = (bounds.unwrap(), orig_bounds.unwrap());
        assert_eq!((b.x0 - o.x0, b.y0 - o.y0), (at.x0 - before.x0, at.y0 - before.y0), "the contents moved with the copy");
    }
    let st = app.session.active().unwrap();
    assert_eq!(st.selected_layers(), [copy], "the copy is the only selected layer");
    assert_eq!(steps(&app), s0 + 1, "one history state");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Move"), "the state is named Move");
    assert_eq!(app.ui.tool, Tool::Artboard, "the Artboard tool stays selected");
}

#[test]
fn undo_takes_the_copy_away() {
    let (mut app, board) = board();
    let from = on_label(&app, board);
    drag(&mut app, from, [0.0, 150.0], egui::Modifiers::ALT);
    assert_eq!(boards(&app).len(), 2);
    assert!(app.session.undo());
    assert_eq!(boards(&app).len(), 1, "one undo removes the copy and its move");
}

#[test]
fn a_plain_label_drag_still_moves_the_board() {
    let (mut app, board) = board();
    let before = rect(&app, board);
    let from = on_label(&app, board);
    drag(&mut app, from, [0.0, 150.0], egui::Modifiers::NONE);
    assert_eq!(boards(&app).len(), 1, "no copy without ⌥");
    assert!(rect(&app, board).y0 > before.y0, "the board itself moved");
}
