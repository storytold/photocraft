//! #12590: a drag that starts on a part of an artboard where no layer has pixels picks nothing (#18150), so it draws the
//! layer marquee and never drags the board, in the Move tool and in the Move that ⌘ summons over another tool with
//! Auto-Select on (#9619). Driven through the canvas host's real press, moves and release.

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

struct Boards {
    app: Box<PhotocraftApp>,
    board: LayerId,
    a: LayerId,
    b: LayerId,
}

fn id(v: &serde_json::Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

/// A 600 × 400 document with one board (40..360 square) holding two opaque squares, A (80..140) and B (200..260),
/// and the board itself selected, as after clicking it in the Layers panel. Auto-Select on, Snap off.
fn boards(tool: Tool) -> Boards {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let board = id(&app.session.execute("layer.new.artboard", json!({"rect": [40, 40, 320, 320], "name": "Board"})).unwrap());
    let mut squares = Vec::new();
    for x in [80, 200] {
        app.session.execute("layer.select", json!({"layer": board.0})).unwrap();
        let l = id(&app.session.execute("layer.new.layer", json!({})).unwrap());
        app.session.execute("layer.moveTo", json!({"layer": l.0, "target": board.0, "position": "into"})).unwrap();
        app.session
            .edit("paint", |doc, _| {
                doc.layer_mut(l).unwrap().surface_mut().unwrap().fill_rect(Rect::new(x, 80, x + 60, 140), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        squares.push(l);
    }
    app.session.execute("layer.select", json!({"layer": board.0})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app.ui.tool_options.move_auto_select = true;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    Boards { app, board, a: squares[0], b: squares[1] }
}

fn board_rect(app: &PhotocraftApp, board: LayerId) -> photocraft_geom::Rect {
    app.session.active().unwrap().doc.layer(board).unwrap().artboard().unwrap().rect
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// A drag from an empty spot of the selected board across both squares selects them and leaves the board in place,
/// with the Move tool and with ⌘ held over the Brush or the Rectangular Marquee.
#[test]
fn a_drag_from_an_empty_board_spot_selects_the_layers_and_leaves_the_board() {
    for (tool, mods) in [(Tool::Move, Modifiers::NONE), (Tool::Brush, Modifiers::COMMAND), (Tool::RectMarquee, Modifiers::COMMAND)] {
        let Boards { mut app, board, a, b } = boards(tool);
        let before = board_rect(&app, board);
        drag(&mut app, [60.0, 60.0], [280.0, 160.0], mods);
        assert_eq!(board_rect(&app, board), before, "{tool:?}: the board stays where it was");
        let st = app.session.active().unwrap();
        let mut selected = st.selected_layers().to_vec();
        selected.sort_by_key(|l| l.0);
        let mut want = vec![a, b];
        want.sort_by_key(|l| l.0);
        assert_eq!(selected, want, "{tool:?}: the marquee selected the two squares it touched, not the board");
        assert_eq!(app.ui.tool, tool, "{tool:?}: the tool is unchanged");
    }
}
