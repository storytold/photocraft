//! Move tool marquee (#2844), as in Photoshop: with Auto-Select on (or ⌘ held with it off), a drag
//! that starts where no layer would be picked (an empty, transparent spot, or the pasteboard
//! outside the canvas) draws a box instead of moving anything. While it is dragged, every layer whose
//! content touches the box now is selected (`layer.selectInRect`; Auto-Select: Group selects their
//! outermost groups), ⇧ adds them to the layers already selected (#28543). A click there selects nothing.

use serde_json::json;

use craft::behavior::kurbo::{Point, Rect};
use craft::imaging::ui::select::SelectWords;
use craft::ui::canvas::ToolContext;
use craft::ui::canvas_controls::Marquee;
use craft::ui::contract::Show as _;
use photocraft_doc::{DocId, LayerId};

use crate::PhotocraftApp;

/// The marquee being dragged, in document pixels.
#[derive(Clone, Debug)]
pub(crate) struct LayerBox {
    start: [f64; 2],
    end: [f64; 2],
    /// The view's zoom at the press, so that the layers and the size shown agree when it changes during the drag.
    zoom: f32,
    /// Where the button went down. Space moves `start` away from it.
    press: [f64; 2],
    /// The pointer left the press point at some step, so the release is not a click there.
    left: bool,
    /// ⇧ at the press: add to the layer selection.
    add: bool,
    /// The actual Move tool skips Position locks. Temporary Move keeps ordinary rectangle picks.
    move_auto_select: bool,
    /// An empty plain marquee from a locked-only hit clears the selection. One from beside the artboards does too
    /// ([`began_beside_boards`]).
    clear_on_empty: bool,
    /// The layer selection the drag began with: what ⇧ adds to, and what a box that touches nothing leaves
    /// unless it clears the selection.
    before: Option<LayersBefore>,
}

/// A document's layer selection at the press.
#[derive(Clone, Debug)]
struct LayersBefore {
    doc: DocId,
    selected: Vec<LayerId>,
    active: Option<LayerId>,
    anchor: Option<LayerId>,
}

impl LayerBox {
    /// What the box takes in: one pixel past the pointer's travel on each side, as the reference
    /// application measures and picks at 100 % and 200 % (#28544). Other zooms and a drag along one axis only
    /// were not measured.
    fn reach(&self) -> Rect {
        let rect = Rect::from_points(Point::new(self.start[0], self.start[1]), Point::new(self.end[0], self.end[1]));
        let measured = (self.zoom == 1.0 || self.zoom == 2.0) && rect.width() > 0.0 && rect.height() > 0.0;
        if measured { rect.inflate(1.0, 1.0) } else { rect }
    }
}

/// Start the marquee at `p` after an empty or locked-only hit. With `move_auto_select`, the
/// real Move tool skips effective Position as well as All locks. Set `clear_on_empty` for its
/// locked-only press so an empty replacement marquee clears the selection.
/// Temporary Move keeps ordinary lock filtering. `zoom` is the zoom of the view that was pressed (the front view is
/// still the one before it during the press), kept for the whole drag.
pub(crate) fn begin(app: &mut PhotocraftApp, p: [f64; 2], zoom: f32, add: bool, move_auto_select: bool, clear_on_empty: bool) {
    let before =
        app.session.active().map(|st| LayersBefore { doc: st.doc.id, selected: st.selection().to_vec(), active: st.active_layer, anchor: st.layer_anchor });
    app.layer_box = Some(LayerBox { start: p, end: p, press: p, left: false, zoom, add, move_auto_select, clear_on_empty, before });
}

/// No visible layer has pixels at document point `p` (locked ones included).
pub(crate) fn empty_at(app: &mut PhotocraftApp, p: [f64; 2]) -> bool {
    app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "list": true})).is_ok_and(|v| v["layers"].as_array().is_some_and(Vec::is_empty))
}

/// [`empty_at`], or an empty spot of an artboard: the topmost layer with pixels at document point `p` (locked ones
/// included) is a board, which is hit anywhere on it but never picked (#18150) and covers the layers below it.
pub(crate) fn empty_or_board_at(app: &mut PhotocraftApp, p: [f64; 2]) -> bool {
    let Ok(hits) = app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "list": true})) else { return false };
    let Some(st) = app.session.active() else { return false };
    let Some(hits) = hits["layers"].as_array() else { return false };
    hits.first().is_none_or(|top| top["layer"].as_u64().and_then(|id| st.doc.layer(photocraft_doc::LayerId(id))).is_some_and(|l| l.artboard().is_some()))
}

impl LayerBox {
    /// The pointer is at `p`, where the end corner follows it. With `reposition` the start corner takes the same
    /// step, so the box moves and keeps its size.
    fn follow(&mut self, p: [f64; 2], reposition: bool) {
        if reposition {
            self.start[0] += p[0] - self.end[0];
            self.start[1] += p[1] - self.end[1];
        }
        self.end = p;
        self.left |= p != self.press;
    }
}

/// The pointer moved to document point `p` while a marquee is dragged (unsnapped, unconstrained):
/// true when a marquee is running. With `reposition` (Space held) the whole box moves (#28545). Selects the layers
/// the box touches now.
pub(crate) fn drag_to(app: &mut PhotocraftApp, p: [f64; 2], reposition: bool) -> bool {
    let Some(b) = app.layer_box.as_mut() else { return false };
    if b.end == p {
        return true;
    }
    b.follow(p, reposition);
    let b = b.clone();
    // Only the box the drag ends with is a step of an action being recorded.
    let steps = app.session.journal.len();
    let _ = crate::menus::development::without_steps(app, |app| select(app, &b));
    app.session.journal.truncate(steps);
    true
}

fn outside(rect: photocraft_geom::Rect, [x, y]: [f64; 2]) -> bool {
    x < f64::from(rect.x0) || y < f64::from(rect.y0) || x >= f64::from(rect.x1) || y >= f64::from(rect.y1)
}

/// Whether the button went down for `b` beside every artboard of a document that has some, with Auto-Select on.
fn began_beside_boards(app: &PhotocraftApp, b: &LayerBox) -> bool {
    let Some(st) = app.session.active() else { return false };
    b.move_auto_select
        && app.ui.tool_options.move_auto_select
        && st.doc.has_artboards()
        && st.doc.layers.iter().filter_map(|layer| layer.artboard()).all(|board| outside(board.rect, b.press))
}

/// Selects the layers the box `b` touches, starting over from the layer selection at the press, so a box that
/// shrank drops layers again. A box without an area touches none, and neither does one drawn in a document that is
/// no longer the active one.
fn select(app: &mut PhotocraftApp, b: &LayerBox) -> Result<(), String> {
    let Some(before) = b.before.as_ref().filter(|before| app.session.active().is_some_and(|st| st.doc.id == before.doc)) else { return Ok(()) };
    restore(app, before)?;
    let (w, h) = (b.end[0] - b.start[0], b.end[1] - b.start[1]);
    if w == 0.0 || h == 0.0 {
        return Ok(());
    }
    // Beside the artboards a box that touches no layer leaves none selected (#28547), as a click does.
    let clear_on_empty = b.clear_on_empty || began_beside_boards(app, b);
    let reach = b.reach();
    let params = json!({
        "x": reach.x0, "y": reach.y0, "width": reach.width(), "height": reach.height(),
        "target": app.ui.tool_options.move_target, "mode": if b.add { "add" } else { "replace" },
        "moveAutoSelect": b.move_auto_select, "clearOnEmpty": clear_on_empty,
    });
    app.run("layer.selectInRect", params).map(|_| ())
}

/// Puts the active document's layer selection back to `before`.
fn restore(app: &mut PhotocraftApp, before: &LayersBefore) -> Result<(), String> {
    let Some(st) = app.session.active() else { return Ok(()) };
    if st.selection() == before.selected && st.active_layer == before.active && st.layer_anchor == before.anchor {
        return Ok(());
    }
    // A layer deleted during the drag (an automation client can) is not selected again.
    let live = |id: &LayerId| st.doc.layer(*id).is_some();
    let selected: Vec<_> = before.selected.iter().copied().filter(live).collect();
    let (active, anchor) = (before.active.filter(live), before.anchor.filter(live));
    photocraft_engine::layer_multi_cmds::set_selection(&mut app.session, selected, active, anchor).map_err(|e| e.to_string())
}

/// Shows why the layers of the box could not be selected.
fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The button came up at document point `p`: selects the layers the box touches, after a last [`drag_to`] step.
/// True when a marquee was running.
pub(crate) fn release(app: &mut PhotocraftApp, p: [f64; 2], reposition: bool) -> bool {
    let Some(mut b) = app.layer_box.take() else { return false };
    b.follow(p, reposition);
    let selected = select(app, &b);
    report(app, selected);
    if !b.left && !b.add {
        // A pasteboard click clears the layer target. With Auto-Select the same goes for
        // empty canvas between artboards. Wait for release so a drag still uses the marquee. A box that Space
        // moved without a size is no click, wherever it ends up (#28545).
        if let Some(st) = app.session.active() {
            let between_boards = !b.clear_on_empty && began_beside_boards(app, &b);
            if outside(st.doc.bounds(), b.press) || between_boards {
                let _ = app.run("select.deselectLayers", json!({}));
            }
        }
    }
    true
}

/// The drag ends (Escape): the layers the box touched last stay selected, as measured in the reference
/// application (#28543).
pub(crate) fn cancel(app: &mut PhotocraftApp) {
    let Some(b) = app.layer_box.take() else { return };
    if b.start != b.end {
        let selected = select(app, &b);
        report(app, selected);
    }
}

/// The width and height of the marquee being dragged, in document pixels, as the readout beside the pointer and the
/// Info panel show them (#28548).
pub(crate) fn size(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let rect = app.layer_box.as_ref()?.reach();
    Some([rect.width(), rect.height()])
}

/// The marquee's W and H beside the pointer while it is dragged, in the selection marquee's words and units
/// (Show Transformation Values hides it, as it hides the drag readout).
pub(crate) fn readout(app: &PhotocraftApp, cx: &mut ToolContext<'_>) {
    let Some([w, h]) = size(app) else { return };
    let (words, units) = (cx.words::<SelectWords>(), cx.units());
    cx.readout(vec![(words.width.clone(), units.pixels(w)), (words.height.clone(), units.pixels(h))]);
}

/// The marquee being dragged, over the canvas `canvas`.
pub(crate) fn show(app: &PhotocraftApp, ui: &mut egui::Ui, canvas: egui::Rect) {
    let Some(b) = app.layer_box.as_ref() else { return };
    let rect = Rect::from_points(Point::new(b.start[0], b.start[1]), Point::new(b.end[0], b.end[1]));
    Marquee::rect(tl!("Layer marquee"), rect).show_at(ui, canvas);
}

#[cfg(test)]
#[path = "move_marquee_empty_artboard_tests.rs"]
mod move_marquee_empty_artboard_tests;

#[cfg(test)]
#[path = "move_marquee_reach_tests.rs"]
mod move_marquee_reach_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::PhotocraftApp;
    use crate::canvas::{ToolEvent, tool_event};
    use crate::state::Tool;

    fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: egui::Modifiers) {
        tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
        tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
        tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
    }

    /// #2844: a drag from the pasteboard selects the layers its box touches (⇧ adds) and moves
    /// nothing.
    #[test]
    fn a_drag_from_an_empty_spot_selects_the_layers_it_touches() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.sync_views();
        let mut ids = Vec::new();
        for x in [8, 40] {
            app.session.execute("layer.new.layer", json!({})).unwrap();
            app.session.execute("select.rect", json!({"x": x, "y": 8, "width": 16, "height": 16})).unwrap();
            app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
            ids.push(app.session.active().unwrap().active_layer.unwrap());
        }
        app.session.execute("select.deselect", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = true;
        drag(&mut app, [-10.0, -10.0], [10.0, 10.0], egui::Modifiers::NONE);
        let st = app.session.active().unwrap();
        assert_eq!(st.selected_layers(), vec![ids[0]], "the box touched the first square only");
        assert_eq!(st.doc.layer(ids[1]).unwrap().surface().unwrap().content_bounds().x0, 40, "nothing moved");
        assert!(app.layer_box.is_none());
        // ⇧ adds the second square, dragged up and left from beyond the right edge.
        drag(&mut app, [70.0, 30.0], [50.0, 20.0], egui::Modifiers::SHIFT);
        let mut sel = app.session.active().unwrap().selected_layers().to_vec();
        sel.sort_unstable_by_key(|l| l.0);
        assert_eq!(sel, ids);
    }

    /// #4923: clicking the pasteboard, but not empty canvas pixels, clears layer targets.
    /// A Shift-click preserves the selection, and a pasteboard drag remains a marquee.
    #[test]
    fn pasteboard_click_deselects_layers_without_affecting_empty_canvas_clicks() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = true;
        let layer = app.session.active().unwrap().active_layer.unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers(), vec![layer]);
        let click = |app: &mut PhotocraftApp, p: [f64; 2], mods| {
            tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, mods);
            tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, mods);
        };
        click(&mut app, [30.0, 30.0], egui::Modifiers::NONE);
        assert_eq!(app.session.active().unwrap().selected_layers(), vec![layer], "empty pixels are still in the canvas");
        click(&mut app, [-10.0, 30.0], egui::Modifiers::SHIFT);
        assert_eq!(app.session.active().unwrap().selected_layers(), vec![layer], "Shift adds, not clears");
        click(&mut app, [-10.0, 30.0], egui::Modifiers::NONE);
        let st = app.session.active().unwrap();
        assert!(st.selected_layers().is_empty() && st.active_layer.is_none());
        assert!(app.layer_box.is_none());
    }

    /// #10665: a fill layer isn't drawn on the pasteboard, so a click there still clears the
    /// layer selection rather than picking it. #23499: pixels hanging past the canvas edge are
    /// picked there, as in the reference application, and the click moves nothing.
    #[test]
    fn pasteboard_click_deselects_over_fill_layers_but_picks_off_canvas_pixels() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "background": "transparent"})).unwrap();
        app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        let off = app.session.active().unwrap().active_layer.unwrap();
        app.session
            .edit("paint past the edge", |doc, _| {
                doc.layer_mut(off).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(-20, 0, 10, 32), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = true;
        let click = |app: &mut PhotocraftApp, x: f64, y: f64| {
            tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, egui::Modifiers::NONE);
            tool_event(app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
        };
        click(&mut app, -10.0, 50.0);
        let st = app.session.active().unwrap();
        assert!(st.selected_layers().is_empty() && st.active_layer.is_none(), "selected {:?}", st.selected_layers());
        click(&mut app, -10.0, 10.0);
        let st = app.session.active().unwrap();
        assert_eq!(st.selected_layers(), vec![off], "the pixels past the edge");
        assert_eq!(st.doc.layer(off).unwrap().surface().unwrap().content_bounds().x0, -20, "nothing moved");
    }

    /// #4058: a drag that starts on the locked Background draws the layer marquee. It does not
    /// open the move-lock dialog, and releasing selects the unlocked layer the box touches.
    #[test]
    fn a_drag_on_the_locked_background_selects_instead_of_erroring() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
        app.sync_views();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 40, "y": 8, "width": 16, "height": 16})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        let paint = app.session.active().unwrap().active_layer.unwrap();
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_auto_select = true;
        drag(&mut app, [8.0, 8.0], [50.0, 20.0], egui::Modifiers::NONE);
        assert!(!app.dialog_open(), "no lock dialog");
        assert!(app.layer_box.is_none());
        assert_eq!(app.session.active().unwrap().selected_layers(), vec![paint]);
    }
}

#[cfg(test)]
#[path = "move_marquee_readout_tests.rs"]
mod move_marquee_readout_tests;

#[cfg(test)]
#[path = "move_marquee_space_tests.rs"]
mod move_marquee_space_tests;
