//! The Move tool's press while pixels are selected (#27053): inside the selection it keeps the active layer and drags the
//! selected pixels; outside it picks a layer as without a selection, and a drag moves whole layers and the selection.
//! Driven through the canvas host's real press, moves and release; the expected results are the reference application's.

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const ON_BLUE: [f64; 2] = [200.0, 80.0];
const ON_GREEN: [f64; 2] = [80.0, 80.0];
const EMPTY: [f64; 2] = [140.0, 170.0];
const RED: Rect = Rect { x0: 20, y0: 20, x1: 100, y1: 100 };
const BLUE: Rect = Rect { x0: 160, y0: 20, x1: 240, y1: 100 };
const GREEN: Rect = Rect { x0: 70, y0: 70, x1: 90, y1: 90 };

struct Fixture {
    app: Box<PhotocraftApp>,
    red: LayerId,
    blue: LayerId,
    green: LayerId,
}

/// Red, Blue beside it and a small Green over Red, bottom to top; Red active and `selected` selected; Move tool.
fn fixture(auto_select: bool, selected: Rect) -> Fixture {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    app.sync_views();
    let [red, blue, green] = [RED, BLUE, GREEN].map(|rect| {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, a| {
                doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    });
    app.run("layer.select", json!({"layer": red.0})).unwrap();
    app.run("select.rect", json!({"x": selected.x0, "y": selected.y0, "width": selected.width(), "height": selected.height()})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = auto_select;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    Fixture { app, red, blue, green }
}

impl Fixture {
    fn click(&mut self, [x, y]: [f64; 2], mods: Modifiers) {
        tool_event(&mut self.app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
        tool_event(&mut self.app, ToolEvent::Up { x, y }, mods);
    }

    /// Drags 30 px right and 40 px down, and drops a piece left floating.
    fn drag(&mut self, [x, y]: [f64; 2], mods: Modifiers) {
        tool_event(&mut self.app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
        tool_event(&mut self.app, ToolEvent::Move { x: x + 15.0, y: y + 20.0, pressure: 1.0 }, mods);
        tool_event(&mut self.app, ToolEvent::Move { x: x + 30.0, y: y + 40.0, pressure: 1.0 }, mods);
        tool_event(&mut self.app, ToolEvent::Up { x: x + 30.0, y: y + 40.0 }, mods);
        self.app.run("select.drop", json!({})).unwrap();
    }

    fn targets(&self) -> Vec<LayerId> {
        self.app.session.active().unwrap().selected_layers().to_vec()
    }

    fn selection(&self) -> Rect {
        self.app.session.active().unwrap().doc.selection.as_ref().expect("the selection stays").content_bounds()
    }

    fn bounds(&self, id: LayerId) -> Rect {
        self.app.session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
    }
}

fn moved(r: Rect) -> Rect {
    r.translate(30, 40)
}

/// Auto-Select off with ⌘, and Auto-Select on without it: the two ways a press picks.
const PICKING: [(bool, Modifiers); 2] = [(false, Modifiers::COMMAND), (true, Modifiers::NONE)];

#[test]
fn a_picking_click_outside_the_selection_picks_the_layer_and_keeps_the_selection() {
    for (auto, mods) in PICKING {
        let mut f = fixture(auto, RED);
        f.click(ON_BLUE, mods);
        assert_eq!((f.targets(), f.selection()), (vec![f.blue], RED), "Auto-Select {auto}");
    }
}

#[test]
fn a_click_that_does_not_pick_keeps_the_active_layer() {
    for (auto, mods) in [(false, Modifiers::NONE), (true, Modifiers::COMMAND)] {
        let mut f = fixture(auto, RED);
        f.click(ON_BLUE, mods);
        assert_eq!((f.targets(), f.selection()), (vec![f.red], RED), "Auto-Select {auto}");
    }
}

#[test]
fn a_click_inside_the_selection_picks_nothing() {
    for (auto, mods) in PICKING {
        let mut f = fixture(auto, RED);
        f.click(ON_GREEN, mods);
        assert_eq!((f.targets(), f.selection()), (vec![f.red], RED), "Auto-Select {auto}");
        // Several selected layers stay selected too, though their pixels can't float.
        f.app.run("layer.select", json!({"layer": f.blue.0, "mode": "add"})).unwrap();
        let both = f.targets();
        f.click(ON_GREEN, mods);
        assert_eq!((both.len(), f.targets()), (2, both), "Auto-Select {auto}");
        assert!(!f.targets().contains(&f.green));
    }
}

#[test]
fn a_click_on_nothing_outside_the_selection_deselects_the_layers_only() {
    let mut f = fixture(true, RED);
    f.click(EMPTY, Modifiers::NONE);
    assert_eq!((f.targets(), f.selection()), (vec![], RED));
}

/// With no layer active (after Deselect Layers) a press inside the selection has no layer to keep: it picks the one under
/// the pointer, and that layer's selected pixels move.
#[test]
fn a_drag_inside_the_selection_with_no_layer_selected_picks_and_moves_its_selected_pixels() {
    for (auto, mods) in PICKING {
        let mut f = fixture(auto, RED);
        f.app.run("select.deselectLayers", json!({})).unwrap();
        assert!(f.targets().is_empty() && f.app.session.active().unwrap().active_layer.is_none());
        f.drag(ON_GREEN, mods);
        // The selection shrinks to the pixels the picked layer had inside it, which all moved.
        assert_eq!((f.targets(), f.selection()), (vec![f.green], moved(GREEN)), "Auto-Select {auto}");
        assert_eq!((f.bounds(f.green), f.bounds(f.red)), (moved(GREEN), RED), "Auto-Select {auto}: only the picked layer's pixels moved");
    }
}

#[test]
fn a_drag_inside_the_selection_moves_the_selected_pixels() {
    let half = Rect { x1: 60, ..RED };
    for (auto, mods) in PICKING {
        let mut f = fixture(auto, half);
        f.drag([40.0, 40.0], mods);
        assert_eq!((f.targets(), f.selection()), (vec![f.red], moved(half)), "Auto-Select {auto}");
        assert_eq!(f.bounds(f.red), Rect::new(50, 20, 100, 140), "Auto-Select {auto}: the other half stayed");
    }
}

#[test]
fn a_drag_outside_the_selection_moves_the_whole_picked_layer_and_the_selection() {
    for (auto, mods) in PICKING {
        // The selection covers a part of Blue as well, which must not be cut out.
        let wide = Rect { x1: 180, ..RED };
        let mut f = fixture(auto, wide);
        f.drag(ON_BLUE, mods);
        assert_eq!((f.targets(), f.selection()), (vec![f.blue], moved(wide)), "Auto-Select {auto}");
        assert_eq!((f.bounds(f.blue), f.bounds(f.red)), (moved(BLUE), RED), "Auto-Select {auto}");
    }
}

#[test]
fn a_drag_outside_the_selection_without_a_pick_moves_the_whole_active_layer() {
    let half = Rect { x1: 60, ..RED };
    // The Move tool itself, and the one ⌘ summons over the Brush, which takes Auto-Select as set.
    for (tool, mods) in [(Tool::Move, Modifiers::NONE), (Tool::Brush, Modifiers::COMMAND)] {
        let mut f = fixture(false, half);
        // Lock image pixels stops a drag of selected pixels, not one of the layer.
        f.app
            .session
            .edit("lock", |doc, a| {
                doc.layer_mut(a.unwrap()).unwrap().locks.pixels = true;
                Ok(())
            })
            .unwrap();
        f.app.ui.tool = tool;
        f.drag(ON_BLUE, mods);
        assert_eq!((f.bounds(f.red), f.bounds(f.blue), f.selection()), (moved(RED), BLUE, moved(half)), "{tool:?}");
    }
}

#[test]
fn an_alt_drag_outside_the_selection_copies_the_whole_picked_layer() {
    let mut f = fixture(true, RED);
    f.drag(ON_BLUE, Modifiers::ALT);
    let copy = f.targets()[0];
    assert!(copy != f.blue && copy != f.red, "the copy is the target");
    assert_eq!((f.bounds(copy), f.bounds(f.blue), f.selection()), (moved(BLUE), BLUE, moved(RED)));
}

#[test]
fn a_background_dragged_from_outside_the_selection_is_refused() {
    let mut f = fixture(false, RED);
    let background = f.app.session.active().unwrap().doc.layers.first().unwrap().id;
    f.app.run("layer.select", json!({"layer": background.0})).unwrap();
    let before = f.app.session.active().unwrap().history.past_len();
    f.drag(EMPTY, Modifiers::NONE);
    assert_eq!((f.app.session.active().unwrap().history.past_len(), f.selection()), (before, RED), "nothing moved");
    assert!(f.app.dialog_open(), "the lock message is shown");
}

/// The piece a drag left floating counts where it is shown, not where it was cut.
#[test]
fn a_floating_piece_is_inside_the_selection_where_it_is_shown() {
    let mut f = fixture(true, RED);
    tool_event(&mut f.app, ToolEvent::Down { x: 30.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut f.app, ToolEvent::Move { x: 130.0, y: 30.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut f.app, ToolEvent::Up { x: 130.0, y: 30.0 }, Modifiers::NONE);
    // The piece now lies over a part of Blue: a press there keeps Red, and one on Green, uncovered, picks it.
    f.click([170.0, 80.0], Modifiers::NONE);
    assert_eq!(f.targets(), vec![f.red]);
    f.click(ON_GREEN, Modifiers::NONE);
    assert_eq!((f.targets(), f.selection()), (vec![f.green], RED.translate(100, 0)));
}
