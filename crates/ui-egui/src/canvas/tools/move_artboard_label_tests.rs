//! #25451: with the Move tool, a press on an artboard's name label selects the board and the Artboard tool, which takes
//! the press's drag; the labels show the arrow with the move cross and an empty spot of a board the plain arrow, also
//! with a selection (outside it a press there draws a marquee). The presses that were not measured (⇧, a locked board,
//! one of several selected boards) and those off the labels stay the Move tool's. Driven through the canvas's real
//! presses, moves and releases.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor, PointerGlyph};
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::canvas::testing;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The issue's document in short: 1000 × 700, Board1 at 50,50-450,450 with a filled layer A at 100,100-200,200, and
/// Board2 at 550,50-950,450 with a layer C at 600,100-700,200. A is selected, with the Move tool and Auto-Select on.
struct Doc {
    app: Box<PhotocraftApp>,
    one: LayerId,
    two: LayerId,
    a: LayerId,
    c: LayerId,
}

fn doc() -> Doc {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let s = &mut app.session;
    let id = |v: serde_json::Value| LayerId(v["layer"].as_u64().unwrap());
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    let mut board = |name: &str, x: i32, layer: &str| {
        let board = id(s.execute("layer.new.artboard", json!({"rect": [x, 50, 400, 400], "name": name})).unwrap());
        let child = id(s.execute("layer.new.layer", json!({"name": layer})).unwrap());
        s.execute("layer.moveTo", json!({"layer": child.0, "target": board.0, "position": "into"})).unwrap();
        s.execute("select.rect", json!({"x": x + 50, "y": 100, "width": 100, "height": 100})).unwrap();
        s.execute("edit.fill", json!({"color": "#c02020"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        (board, child)
    };
    let (one, a) = board("Board1", 50, "A");
    let (two, c) = board("Board2", 550, "C");
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    testing::shown(&mut app);
    Doc { app, one, two, a, c }
}

impl Doc {
    fn rect(&self, board: LayerId) -> photocraft_geom::Rect {
        self.app.session.active().unwrap().doc.layer(board).unwrap().artboard().unwrap().rect
    }

    fn pixels(&self, layer: LayerId) -> photocraft_geom::Rect {
        self.app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().content_bounds()
    }

    fn selected(&self) -> Vec<LayerId> {
        self.app.session.active().unwrap().selected_layers().to_vec()
    }

    fn steps(&self) -> usize {
        self.app.session.active().unwrap().history.past_len()
    }

    /// A point on the board's name label: just above its top-left corner on screen, where the name shows.
    fn label(&self, board: LayerId) -> [f64; 2] {
        let zoom = testing::view(&self.app).expect("the canvas was shown").zoom;
        let r = self.rect(board);
        [f64::from(r.x0) + 8.0 / zoom, f64::from(r.y0) - 10.0 / zoom]
    }

    fn drag(&mut self, from: [f64; 2], by: [f64; 2], mods: Modifiers) {
        testing::press(&mut self.app, from, mods);
        testing::move_to(&mut self.app, [from[0] + by[0] / 2.0, from[1] + by[1] / 2.0], mods);
        testing::move_to(&mut self.app, [from[0] + by[0], from[1] + by[1]], mods);
        testing::release(&mut self.app, [from[0] + by[0], from[1] + by[1]], mods);
    }

    /// The cursor the pointer shows at `at`, whoever asked for it.
    fn cursor(&mut self, at: [f64; 2]) -> Option<Cursor> {
        testing::move_to(&mut self.app, at, Modifiers::NONE);
        craft::ui::runtime::cursor::current(self.app.ctx())
    }
}

#[test]
fn a_click_on_a_label_selects_the_board_and_the_artboard_tool() {
    let mut d = doc();
    let (steps, before, at) = (d.steps(), d.rect(d.one), d.label(d.one));
    // Board1 already holds the active layer A: the board takes its place in the selection all the same.
    testing::press(&mut d.app, at, Modifiers::NONE);
    assert_eq!(d.app.ui.tool, Tool::Artboard, "from the press on");
    testing::release(&mut d.app, at, Modifiers::NONE);
    assert_eq!(d.selected(), [d.one]);
    assert_eq!(d.app.ui.tool, Tool::Artboard, "it stays");
    assert_eq!((d.steps(), d.rect(d.one)), (steps, before), "nothing moved, no history state");
}

#[test]
fn a_drag_on_a_label_moves_the_board_with_its_contents_in_one_step() {
    let mut d = doc();
    let (steps, board, pixels, at) = (d.steps(), d.rect(d.two), d.pixels(d.c), d.label(d.two));
    d.drag(at, [-30.0, 20.0], Modifiers::NONE);
    assert_eq!(d.rect(d.two), board.translate(-30, 20));
    assert_eq!(d.pixels(d.c), pixels.translate(-30, 20), "its layer goes along");
    assert_eq!((d.selected(), d.app.ui.tool), (vec![d.two], Tool::Artboard));
    assert_eq!(d.steps(), steps + 1);
    assert_eq!(d.app.session.active().unwrap().history.undo_label(), Some("Move"));
}

#[test]
fn an_alt_drag_on_a_label_drops_a_copy_as_with_the_artboard_tool() {
    let mut d = doc();
    let (steps, board, at) = (d.steps(), d.rect(d.two), d.label(d.two));
    d.drag(at, [0.0, 60.0], Modifiers::ALT);
    assert_eq!(d.rect(d.two), board, "the original stays");
    assert_eq!(d.app.session.active().unwrap().doc.artboards().len(), 3);
    assert_eq!((d.steps(), d.app.ui.tool), (steps + 1, Tool::Artboard));
}

#[test]
fn a_label_shows_the_move_cross_and_an_empty_spot_of_a_board_the_plain_arrow() {
    let cross = Some(Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))));
    let mut d = doc();
    let at = d.label(d.one);
    assert_eq!(d.cursor(at), cross, "over the label");
    assert_eq!(d.cursor([350.0, 350.0]), Some(Cursor::System(CursorIcon::Default)), "over an empty spot of the board");
    assert_eq!(d.cursor([150.0, 150.0]), cross, "over a layer in the board");
    assert_eq!(d.cursor([500.0, 600.0]), cross, "off the boards");
    d.app.run("select.rect", json!({"x": 100, "y": 100, "width": 50, "height": 50})).unwrap();
    let arrow = Some(Cursor::System(CursorIcon::Default));
    assert_eq!(d.cursor([350.0, 350.0]), arrow, "with selected pixels, outside them: a press there draws a marquee");
    assert_eq!(d.cursor([120.0, 120.0]), arrow, "inside the selection: a drag moves the selected pixels");
    d.app.run("select.deselect", json!({})).unwrap();
    d.app.ui.tool_options.move_auto_select = false;
    assert_eq!(d.cursor([350.0, 350.0]), cross, "Auto-Select off: a drag there moves the selected layer");
}

#[test]
fn a_press_off_the_label_stays_the_move_tools() {
    let mut d = doc();
    let (board, pixels) = (d.rect(d.one), d.pixels(d.a));
    d.drag([150.0, 150.0], [40.0, 30.0], Modifiers::NONE);
    assert_eq!(d.pixels(d.a), pixels.translate(40, 30), "the layer moves");
    assert_eq!((d.rect(d.one), d.app.ui.tool), (board, Tool::Move));
}

/// The presses on a label that were not measured keep the Move tool and the boards where they are.
#[test]
fn unmeasured_label_presses_stay_the_move_tools() {
    let kept = |d: &mut Doc, mods: Modifiers, case: &str| {
        let (board, at) = (d.rect(d.two), d.label(d.two));
        testing::click(&mut d.app, at, mods);
        assert_eq!((d.rect(d.two), d.app.ui.tool), (board, Tool::Move), "{case}");
    };
    kept(&mut doc(), Modifiers::SHIFT, "⇧");
    kept(&mut doc(), Modifiers::COMMAND, "⌘");

    let mut d = doc();
    d.app.run("layer.select", json!({"layer": d.two.0})).unwrap();
    d.app.run("layer.lockLayers", json!({"all": true})).unwrap();
    d.app.run("layer.select", json!({"layer": d.a.0})).unwrap();
    kept(&mut d, Modifiers::NONE, "a locked board");

    let mut d = doc();
    d.app.run("layer.select", json!({"layer": d.one.0})).unwrap();
    d.app.run("layer.select", json!({"layer": d.two.0, "mode": "add"})).unwrap();
    kept(&mut d, Modifiers::NONE, "one of two selected boards");

    let mut d = doc();
    let at = d.label(d.two);
    testing::secondary_click(&mut d.app, at, Modifiers::NONE);
    assert_eq!(d.app.ui.tool, Tool::Move, "a right-click");
}
